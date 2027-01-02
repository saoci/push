use super::*;
use crate::{auth, delivery::socket};
use axum::{extract::WebSocketUpgrade, http::HeaderMap, response::Response};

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
        .on_upgrade(move |socket| socket::serve(app, socket, id, digest, target)))
}
