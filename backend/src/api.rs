pub mod backup;
pub mod compat;
pub mod dns;
pub mod github;
pub mod history;
pub mod hooks;
pub mod manage;
pub mod monitors;
pub mod push;
pub mod session;
pub mod socket;
pub mod status_pages;
pub mod system;
pub mod templates;
pub mod tokens;
use crate::{
    Result, Shared, invalid,
    store::{Channel, Counts, Edit, Filter, History},
};
use axum::{
    Json,
    extract::{FromRequest, Path, Query, Request, State},
    http::StatusCode,
};
use serde::{Deserialize, de::DeserializeOwned};

// Keep Axum's plain-text rejection and status without echoing private input
// from Serde's error (including an unknown field name or an invalid value).
pub struct SensitiveJson<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for SensitiveJson<T> {
    type Rejection = (StatusCode, &'static str);

    async fn from_request(req: Request, state: &S) -> std::result::Result<Self, Self::Rejection> {
        Json::from_request(req, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|err| {
                let status = err.status();
                let message = match status {
                    StatusCode::PAYLOAD_TOO_LARGE => "请求体过大",
                    StatusCode::UNSUPPORTED_MEDIA_TYPE => "请使用 JSON 请求体",
                    _ => "请检查 JSON 格式和字段类型",
                };
                (status, message)
            })
    }
}

pub async fn channels(State(app): State<Shared>) -> Result<Json<Vec<Channel>>> {
    Ok(Json(app.db.channels().await?))
}

pub async fn create(
    State(app): State<Shared>,
    SensitiveJson(input): SensitiveJson<Edit>,
) -> Result<(StatusCode, Json<Channel>)> {
    let ch = app.db.save(None, input, app.local_hooks).await?;
    app.runtime.changed();
    Ok((StatusCode::CREATED, Json(ch)))
}

pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    SensitiveJson(input): SensitiveJson<Edit>,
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
    Ok(Json(app.db.stats(parse_edges(&p.edges)?).await?))
}

fn parse_edges(edges: &str) -> Result<Vec<i64>> {
    // Browser-local midnights include daylight saving transitions.
    let edges = edges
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
    Ok(edges)
}
