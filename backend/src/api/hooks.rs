use super::*;
use crate::{
    auth::Scope,
    store::hooks::{Entry, Hook},
};
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct Sample {
    hook: Hook,
    payload: Value,
}

pub async fn preview(Json(sample): Json<Sample>) -> Result<Json<Value>> {
    sample.hook.validate()?;
    let plan = sample.hook.transform(&sample.payload)?.normalize(false)?;
    Ok(Json(json!({"message":plan.body,"async":plan.queued})))
}

pub async fn list(State(app): State<Shared>) -> Result<Json<Vec<Entry>>> {
    Ok(Json(app.db.hooks().await?))
}
pub async fn create(
    State(app): State<Shared>,
    Json(hook): Json<Hook>,
) -> Result<(StatusCode, Json<Value>)> {
    let (id, key) = app.db.save_hook(None, hook).await?;
    Ok((StatusCode::CREATED, Json(json!({"id":id,"key":key}))))
}
pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(hook): Json<Hook>,
) -> Result<StatusCode> {
    app.db.save_hook(Some(id), hook).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn delete(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.delete_hook(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn rotate(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Value>> {
    Ok(Json(json!({"key":app.db.rotate_hook(id).await?})))
}

pub async fn receive(
    State(app): State<Shared>,
    Path(key): Path<String>,
    bytes: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>)> {
    let hook = app.db.hook(key).await?;
    let payload =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Webhook 需要 JSON 请求体"))?;
    let plan = hook.transform(&payload)?.normalize(false)?;
    let (status, Json(report)) = push::dispatch(app, Scope::Fixed(hook.channel_id), plan).await?;
    Ok((
        status,
        Json(json!({"success":report.success,"uuid":report.uuid})),
    ))
}
