pub mod backup;
pub mod compat;
pub mod dns;
pub mod github;
pub mod history;
pub mod hooks;
pub mod manage;
pub mod monitors;
pub mod push;
pub mod status_pages;
pub mod templates;
pub mod tokens;
use crate::{
    Result, Shared, invalid,
    store::{Channel, Counts, Edit, Filter, History},
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;

pub async fn channels(State(app): State<Shared>) -> Result<Json<Vec<Channel>>> {
    Ok(Json(app.db.channels().await?))
}

pub async fn create(
    State(app): State<Shared>,
    Json(input): Json<Edit>,
) -> Result<(StatusCode, Json<Channel>)> {
    let ch = app.db.save(None, input, app.local_hooks).await?;
    app.runtime.changed();
    Ok((StatusCode::CREATED, Json(ch)))
}

pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<Edit>,
) -> Result<Json<Channel>> {
    let disconnect = input.kind == "websocket" && (!input.enabled || !input.secret.is_empty());
    let ch = app.db.save(Some(id), input, app.local_hooks).await?;
    if disconnect {
        app.runtime.clients.reconfigure(&ch);
    }
    app.runtime.changed();
    Ok(Json(ch))
}

pub async fn delete(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.delete(id).await?;
    app.runtime.clients.forget(id);
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn set_default(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.set_default(id).await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn history(State(app): State<Shared>, Query(f): Query<Filter>) -> Result<Json<History>> {
    Ok(Json(app.db.history(f).await?))
}

#[derive(Deserialize)]
pub struct Period {
    edges: String,
}

pub async fn stats(
    State(app): State<Shared>,
    Query(p): Query<Period>,
) -> Result<Json<Vec<Counts>>> {
    // Browser-local midnights include daylight saving transitions.
    let edges = p
        .edges
        .split(',')
        .map(|s| s.parse::<i64>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| invalid("无效的日期"))?;
    if !(2..=32).contains(&edges.len())
        || edges
            .windows(2)
            .any(|w| !(1..=93600).contains(&w[1].saturating_sub(w[0])))
    {
        return Err(invalid("无效的时间范围"));
    }
    Ok(Json(app.db.stats(edges).await?))
}
