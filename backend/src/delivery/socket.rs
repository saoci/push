use super::{Channel, Delivery, Message};
use crate::{Result, Shared, auth, render};
use axum::{
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message as Frame, WebSocket},
    },
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, sync::Mutex, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, oneshot};

struct Packet {
    body: String,
    sent: oneshot::Sender<()>,
}
struct Peer {
    key: String,
    sink: mpsc::Sender<Packet>,
}
#[derive(Default)]
pub struct Clients(Mutex<HashMap<i64, Peer>>);

impl Clients {
    pub fn disconnect(&self, id: i64) {
        self.0.lock().unwrap().remove(&id);
    }

    pub async fn send(&self, ch: &Channel, m: &Message) -> Delivery<()> {
        let sink = self
            .0
            .lock()
            .unwrap()
            .get(&ch.id)
            .filter(|peer| peer.key == auth::digest(&ch.secret))
            .map(|peer| peer.sink.clone())
            .ok_or("WebSocket 客户端未连接")?;
        let body = json!({"title":m.title,"description":m.description,"content":m.content,
            "url":m.link(),"html_content":render::content(&m.body),"to":m.to,"uuid":m.uuid})
        .to_string();
        let (sent, done) = oneshot::channel();
        sink.try_send(Packet { body, sent })
            .map_err(|_| "WebSocket 客户端忙或已离线")?;
        done.await
            .map_err(|_| super::Failure::Unknown("WebSocket 写入中断，结果未知".into()))
    }
}

#[derive(Deserialize)]
pub struct Key {
    secret: Option<String>,
    channel: Option<String>,
}

pub async fn register(
    State(app): State<Shared>,
    Path(name): Path<String>,
    Query(query): Query<Key>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let key = auth::credential(&headers)
        .or(query.secret.as_deref())
        .ok_or(auth::DENIED)?;
    if !(24..=256).contains(&key.len()) {
        return Err(auth::DENIED);
    }
    let channels = app.db.channels().await?;
    // Older clients address /admin?channel=... . A key shared by several
    // channels must never silently attach the client to the first one.
    let selected = query.channel.as_deref().filter(|s| !s.is_empty());
    let mut matching = channels.iter().filter(|ch| {
        ch.kind == "websocket"
            && ch.enabled
            && (name == "admin" || ch.name == name)
            && selected.is_none_or(|s| ch.name == s)
            && bool::from(ch.secret.as_bytes().ct_eq(key.as_bytes()))
    });
    let ch = matching.next().ok_or(auth::DENIED)?;
    if matching.next().is_some() {
        return Err(auth::DENIED);
    }
    let (id, digest) = (ch.id, auth::digest(&ch.secret));
    Ok(ws
        .max_message_size(16384)
        .max_frame_size(16384)
        .on_upgrade(move |socket| serve(app, socket, id, digest)))
}

async fn serve(app: Shared, mut socket: WebSocket, id: i64, key: String) {
    let mut stop = app.runtime.stop.subscribe();
    let clients = &app.runtime.clients;
    let (sink, mut packets) = mpsc::channel(16);
    let weak = sink.downgrade();
    clients.0.lock().unwrap().insert(id, Peer { key, sink });
    let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
    let mut pending = false;
    while !*stop.borrow() {
        tokio::select! {
            _ = stop.changed() => break,
            incoming = socket.recv() => match incoming {
                Some(Ok(Frame::Pong(_))) => pending = false,
                Some(Ok(Frame::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => (), // tungstenite automatically replies to pings
            },
            _ = heartbeat.tick() => {
                let ping = socket.send(Frame::Ping(Default::default()));
                if pending || !matches!(tokio::time::timeout(Duration::from_secs(10), ping).await, Ok(Ok(()))) {
                    break;
                }
                pending = true;
            },
            event = packets.recv() => {
                let Some(pkt) = event else { break };
                if pkt.sent.is_closed() {
                    continue;
                }
                let write = socket.send(Frame::Text(pkt.body.into()));
                let sent = tokio::time::timeout(Duration::from_secs(10), write).await;
                if !matches!(sent, Ok(Ok(()))) {
                    break;
                }
                let _ = pkt.sent.send(());
            }
        }
    }
    if let Some(current) = weak.upgrade() {
        let mut peers = clients.0.lock().unwrap();
        if peers
            .get(&id)
            .is_some_and(|v| v.sink.same_channel(&current))
        {
            peers.remove(&id);
        }
    }
}
