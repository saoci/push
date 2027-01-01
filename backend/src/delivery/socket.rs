use super::{Channel, Delivery, Message};
use crate::{Result, Shared, auth, render};
use axum::{
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{CloseFrame, Message as Frame, WebSocket},
    },
    http::HeaderMap,
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, oneshot};

struct Packet {
    body: String,
    sent: oneshot::Sender<()>,
}
// A close frame reports lifecycle events without adding control messages
// to the JSON notification stream consumed by existing clients.
#[derive(Clone, Copy)]
struct End(u16, &'static str);
const REPLACED: End = End(4001, "连接已被其他客户端替换");
const DISABLED: End = End(4002, "通道已停用");
const ROTATED: End = End(4003, "连接密钥已更新");
const REMOVED: End = End(4004, "通道已删除");
const TIMEOUT: End = End(4005, "心跳超时");
const SHUTDOWN: End = End(1001, "服务正在关闭");
const CLOSED: End = End(1000, "客户端已断开");
const LOST: End = End(1011, "连接中断");

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

struct Peer {
    key: String,
    sink: mpsc::Sender<Packet>,
    close: oneshot::Sender<End>,
}

#[derive(Default, Clone, Serialize)]
pub struct Connection {
    channel_id: i64,
    online: bool,
    connected_at: Option<u64>,
    last_heartbeat_at: Option<u64>,
    disconnected_at: Option<u64>,
    disconnect_code: Option<u16>,
    disconnect_reason: Option<&'static str>,
}

#[derive(Default)]
struct Slot {
    info: Connection,
    peer: Option<Peer>,
}

impl Slot {
    fn close(&mut self, reason: End) {
        if let Some(peer) = self.peer.take() {
            self.info.online = false;
            self.info.disconnected_at = Some(now());
            self.info.disconnect_code = Some(reason.0);
            self.info.disconnect_reason = Some(reason.1);
            let _ = peer.close.send(reason);
        }
    }

    fn owns(&self, sink: &mpsc::Sender<Packet>) -> bool {
        self.peer
            .as_ref()
            .is_some_and(|p| p.sink.same_channel(sink))
    }
}

#[derive(Clone, Default)]
pub struct Clients(Arc<Mutex<HashMap<i64, Slot>>>);

impl Clients {
    pub fn connections(&self, ids: Vec<i64>) -> Vec<Connection> {
        let slots = self.0.lock().unwrap();
        ids.into_iter()
            .map(|channel_id| {
                slots
                    .get(&channel_id)
                    .map(|s| s.info.clone())
                    .unwrap_or(Connection {
                        channel_id,
                        ..Default::default()
                    })
            })
            .collect()
    }

    fn attach(&self, id: i64, peer: Peer) {
        let mut slots = self.0.lock().unwrap();
        let slot = slots.entry(id).or_default();
        slot.close(REPLACED);
        slot.info.channel_id = id;
        slot.info.online = true;
        slot.info.connected_at = Some(now());
        slot.info.last_heartbeat_at = None;
        slot.peer = Some(peer);
    }

    fn heartbeat(&self, id: i64, sink: &mpsc::Sender<Packet>) {
        if let Some(slot) = self.0.lock().unwrap().get_mut(&id).filter(|s| s.owns(sink)) {
            slot.info.last_heartbeat_at = Some(now());
        }
    }

    fn detach(&self, id: i64, sink: &mpsc::Sender<Packet>, reason: End) -> bool {
        // The old task may finish after its replacement has already connected.
        let mut slots = self.0.lock().unwrap();
        if let Some(slot) = slots.get_mut(&id).filter(|s| s.owns(sink)) {
            slot.close(reason);
            return true;
        }
        false
    }

    pub fn reconfigure(&self, ch: &Channel) {
        if !ch.enabled {
            self.disable(ch.id);
        } else if let Some(slot) = self.0.lock().unwrap().get_mut(&ch.id)
            && slot
                .peer
                .as_ref()
                .is_some_and(|peer| peer.key != auth::digest(&ch.secret))
        {
            slot.close(ROTATED);
        }
    }

    pub fn disable(&self, id: i64) {
        if let Some(slot) = self.0.lock().unwrap().get_mut(&id) {
            slot.close(DISABLED);
        }
    }

    pub fn forget(&self, id: i64) {
        if let Some(mut slot) = self.0.lock().unwrap().remove(&id) {
            slot.close(REMOVED);
        }
    }

    pub async fn send(&self, ch: &Channel, m: &Message) -> Delivery<()> {
        let sink = self
            .0
            .lock()
            .unwrap()
            .get(&ch.id)
            .and_then(|slot| slot.peer.as_ref())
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
    // Legacy clients address /admin?channel=... . An ambiguous key must
    // never silently select the first matching destination.
    let selected = query.channel.filter(|s| !s.is_empty());
    let target = if name == "admin" {
        selected
    } else {
        if selected.is_some_and(|s| s != name) {
            return Err(auth::DENIED);
        }
        Some(name)
    };
    let digest = auth::digest(key);
    let id = app
        .db
        .with_websocket(target.clone(), digest.clone(), Ok)
        .await?;
    Ok(ws
        .max_message_size(16384)
        .max_frame_size(16384)
        .on_upgrade(move |socket| serve(app, socket, id, digest, target)))
}

async fn serve(app: Shared, mut socket: WebSocket, id: i64, key: String, target: Option<String>) {
    let mut stop = app.runtime.stop.subscribe();
    let clients = app.runtime.clients.clone();
    let (sink, mut packets) = mpsc::channel(16);
    let (close, kicked) = oneshot::channel();
    let peer = Peer {
        key: key.clone(),
        sink: sink.clone(),
        close,
    };
    let attached = app
        .db
        .with_websocket(target, key, move |current| {
            if current != id {
                return Err(auth::DENIED);
            }
            clients.attach(id, peer);
            Ok(())
        })
        .await;
    let clients = &app.runtime.clients;
    let reason = if attached.is_err() {
        ROTATED
    } else {
        app.runtime.changed();
        let end = if *stop.borrow() {
            SHUTDOWN
        } else {
            tokio::select! {
                biased;
                reason = kicked => reason.unwrap_or(LOST),
                _ = stop.changed() => SHUTDOWN,
                reason = listen(
                    &mut socket, &mut packets, clients, id, &sink, Duration::from_secs(30)
                ) => reason,
            }
        };
        if clients.detach(id, &sink, end) {
            app.runtime.changed();
        }
        end
    };
    drop(packets);
    if reason.0 == CLOSED.0 {
        // tungstenite queues its reply when receiving a peer's Close.
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            futures_util::SinkExt::flush(&mut socket),
        )
        .await;
        return;
    }
    let frame = CloseFrame {
        code: reason.0,
        reason: reason.1.into(),
    };
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        socket.send(Frame::Close(Some(frame))),
    )
    .await;
}

async fn listen(
    socket: &mut WebSocket,
    packets: &mut mpsc::Receiver<Packet>,
    clients: &Clients,
    id: i64,
    sink: &mpsc::Sender<Packet>,
    period: Duration,
) -> End {
    let mut heartbeat = tokio::time::interval(period);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending = false;
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Frame::Pong(_))) if pending => {
                    pending = false;
                    clients.heartbeat(id, sink);
                }
                Some(Ok(Frame::Close(_))) => return CLOSED,
                Some(Err(_)) | None => return LOST,
                Some(Ok(_)) => (), // tungstenite automatically replies to pings
            },
            _ = heartbeat.tick() => {
                if pending {
                    return TIMEOUT;
                }
                let ping = socket.send(Frame::Ping(Default::default()));
                if !matches!(tokio::time::timeout(Duration::from_secs(10), ping).await, Ok(Ok(()))) {
                    return LOST;
                }
                pending = true;
            },
            event = packets.recv() => {
                let Some(pkt) = event else { return LOST };
                if pkt.sent.is_closed() {
                    continue;
                }
                let write = socket.send(Frame::Text(pkt.body.into()));
                if !matches!(tokio::time::timeout(Duration::from_secs(10), write).await, Ok(Ok(()))) {
                    return LOST;
                }
                let _ = pkt.sent.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::get};
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn unresponsive_client_is_detected_at_the_next_heartbeat() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let url = format!("ws://{}/test", listener.local_addr().unwrap());
        let (sent, mut result) = mpsc::unbounded_channel();
        let route = get(move |upgrade: WebSocketUpgrade| async move {
            upgrade.on_upgrade(move |mut socket| async move {
                let (sink, mut packets) = mpsc::channel(1);
                let reason = listen(
                    &mut socket,
                    &mut packets,
                    &Clients::default(),
                    1,
                    &sink,
                    Duration::from_millis(50),
                )
                .await;
                let _ = sent.send(reason.0);
            })
        });
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/test", route))
                .await
                .unwrap()
        });
        let (_idle, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let code = tokio::time::timeout(Duration::from_secs(3), result.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(code, 4005);
        server.abort();
    }
}
