use super::*;
use crate::{
    auth::Scope,
    input::Body,
    monitor,
    store::monitors::{self, Config, notification},
};
use serde_json::Value;

#[derive(Deserialize)]
pub struct SummaryQuery {
    edges: Option<String>,
}

pub async fn overview(
    State(app): State<Shared>,
    Query(query): Query<SummaryQuery>,
) -> Result<Json<Value>> {
    let edges = query.edges.as_deref().map(parse_edges).transpose()?;
    Ok(Json(
        app.db
            .read(async |db| monitors::overview(db, edges.as_deref()).await)
            .await?,
    ))
}
pub async fn list(State(app): State<Shared>) -> Result<Json<Vec<Value>>> {
    Ok(Json(
        app.db.read(async |db| monitors::list(db).await).await?,
    ))
}
pub async fn detail(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Value>> {
    Ok(Json(
        app.db
            .read(async move |db| monitors::detail(db, id).await)
            .await?,
    ))
}
async fn save(app: Shared, id: Option<i64>, config: Config) -> Result<Json<Value>> {
    let local = app.local_monitors;
    let result = app
        .db
        .run(async move |db| monitors::save(db, id, config, local).await)
        .await?;
    app.runtime.monitor_changed();
    Ok(Json(result))
}
pub async fn create(
    State(app): State<Shared>,
    SensitiveJson(config): SensitiveJson<Config>,
) -> Result<(StatusCode, Json<Value>)> {
    Ok((StatusCode::CREATED, save(app, None, config).await?))
}
pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    SensitiveJson(config): SensitiveJson<Config>,
) -> Result<Json<Value>> {
    save(app, Some(id), config).await
}
#[derive(Deserialize)]
pub struct Pause {
    paused: bool,
}
pub async fn pause(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<Pause>,
) -> Result<StatusCode> {
    app.db
        .run(async move |db| monitors::pause(db, id, input.paused).await)
        .await?;
    app.runtime.monitor_changed();
    Ok(StatusCode::NO_CONTENT)
}
pub async fn delete(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db
        .run(async move |db| monitors::remove(db, id).await)
        .await?;
    app.runtime.monitor_changed();
    Ok(StatusCode::NO_CONTENT)
}
pub async fn check(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    monitor::check(&app, id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn rotate(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Value>> {
    Ok(Json(
        app.db
            .run(async move |db| monitors::rotate(db, id).await)
            .await?,
    ))
}
pub async fn heartbeat(State(app): State<Shared>, Path(key): Path<String>) -> Result<StatusCode> {
    app.db
        .run(async move |db| monitors::heartbeat(db, key).await)
        .await?;
    app.runtime.monitor_changed();
    Ok(StatusCode::NO_CONTENT)
}
pub async fn test(State(app): State<Shared>, Path(id): Path<i64>) -> Result<push::Reply> {
    let (channel_id, plan) = app
        .db
        .read(async move |db| notification::test_plan(db, id).await)
        .await?;
    push::dispatch(
        app,
        channel_id.map(Scope::Fixed).unwrap_or(Scope::All),
        plan,
    )
    .await
}

pub async fn preview(
    State(app): State<Shared>,
    SensitiveJson(input): SensitiveJson<notification::Preview>,
) -> Result<Json<Body>> {
    Ok(Json(
        app.db
            .read(async move |db| notification::preview(db, input).await)
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mute {
    until: i64,
}
pub async fn mute(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<Mute>,
) -> Result<StatusCode> {
    app.db
        .run(async move |db| {
            monitors::mute(db, id, (input.until != 0).then_some(input.until)).await
        })
        .await?;
    app.runtime.monitor_changed();
    Ok(StatusCode::NO_CONTENT)
}
