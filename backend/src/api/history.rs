use super::SensitiveJson;
use crate::{Error, Result, Shared, auth, input::Input, invalid, render, store::Message};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        Html, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::{Stream, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{convert::Infallible, time::Duration};

pub async fn preview(SensitiveJson(input): SensitiveJson<Input>) -> Result<Json<Value>> {
    let body = input.normalize(false)?.body;
    Ok(Json(json!({"html":render::content(&body)})))
}

pub async fn page(State(app): State<Shared>, Path(link): Path<String>) -> Result<Html<String>> {
    let msg = app.db.shared(link).await?;
    Ok(Html(render::page(&msg.body, &app.db.site().await?)))
}

pub async fn detail(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Message>> {
    Ok(Json(app.db.detail(id).await?))
}

pub async fn remove(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    if app.db.delete_messages(Some(id), 0).await? == 0 {
        return Err(Error(StatusCode::CONFLICT, "消息已删除或仍在投递"));
    }
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Purge {
    confirm: String,
    #[serde(default)]
    days: u32,
}

pub async fn clear(State(app): State<Shared>, Query(q): Query<Purge>) -> Result<Json<Value>> {
    if q.confirm != "delete" || q.days > 3650 {
        return Err(invalid("请确认清理范围"));
    }
    let n = app.db.delete_messages(None, q.days).await?;
    app.runtime.changed();
    Ok(Json(json!({"deleted":n})))
}

// Only broadcast invalidations, never message text. Each idle connection
// periodically rechecks the same cookie + client header as every admin route.
pub async fn events(
    State(app): State<Shared>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let changes = app.runtime.events.subscribe();
    stream_events(app, headers, changes)
}

pub async fn monitor_events(
    State(app): State<Shared>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let changes = app.runtime.monitor_events.subscribe();
    stream_events(app, headers, changes)
}

fn stream_events(
    app: Shared,
    headers: HeaderMap,
    changes: tokio::sync::watch::Receiver<u64>,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let shutdown = app.runtime.stop.subscribe();
    let stream = stream::unfold(
        (changes, shutdown, true),
        move |(mut changes, mut shutdown, initial)| {
            let app = app.clone();
            let headers = headers.clone();
            async move {
                loop {
                    if *shutdown.borrow() || auth::verify(&app, &headers).is_err() {
                        return None;
                    }
                    if initial || changes.has_changed().ok()? {
                        let rev = *changes.borrow_and_update();
                        return Some((
                            Ok(Event::default().data(rev.to_string())),
                            (changes, shutdown, false),
                        ));
                    }
                    tokio::select! {
                        _ = shutdown.changed() => return None,
                        _ = tokio::time::sleep(Duration::from_secs(20)) => (),
                        v = changes.changed() => {
                            v.ok()?;
                            changes.mark_changed();
                        }
                    }
                }
            }
        },
    );
    Sse::new(stream).keep_alive(KeepAlive::default())
}

pub async fn batch(
    State(app): State<Shared>,
    Path(uuid): Path<String>,
) -> Result<Json<crate::store::BatchStatus>> {
    Ok(Json(app.db.status(auth::Scope::All, uuid).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retry {
    ids: Vec<i64>,
}

pub async fn retry(
    State(app): State<Shared>,
    Path(uuid): Path<String>,
    Json(selected): Json<Retry>,
) -> Result<(StatusCode, Json<Value>)> {
    let guard = app.runtime.stop.subscribe();
    if *guard.borrow() {
        return Err(Error(StatusCode::SERVICE_UNAVAILABLE, "服务正在关闭"));
    }
    let (child, count) = app
        .db
        .retry_selected(auth::Scope::All, uuid, Some(selected.ids))
        .await?;
    app.runtime.changed();
    app.runtime.wake.notify_waiters();
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"uuid":child,"count":count})),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    hours: u32,
}

pub async fn share(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<Share>,
) -> Result<Json<Message>> {
    let message = app.db.share(id, Some(input.hours)).await?;
    app.runtime.changed();
    Ok(Json(message))
}

pub async fn revoke(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.share(id, None).await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Interval {
    from: i64,
    until: i64,
}
pub async fn breakdown(
    State(app): State<Shared>,
    Query(range): Query<Interval>,
) -> Result<Json<crate::store::Breakdown>> {
    Ok(Json(app.db.breakdown(range.from, range.until).await?))
}
