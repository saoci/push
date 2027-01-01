use super::*;
use crate::{auth, store::Settings};

pub async fn token(
    State(app): State<Shared>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>> {
    let token = auth::random_key()?;
    app.db.token(id, Some(auth::digest(&token))).await?;
    Ok(Json(serde_json::json!({"token":token})))
}

pub async fn revoke(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.token(id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn settings(State(app): State<Shared>) -> Result<Json<Settings>> {
    Ok(Json(app.db.settings().await?))
}

pub async fn configure(
    State(app): State<Shared>,
    Json(cfg): Json<Settings>,
) -> Result<Json<Settings>> {
    let cfg = app.db.configure(cfg).await?;
    app.runtime
        .rpm
        .store(cfg.rpm, std::sync::atomic::Ordering::Relaxed);
    app.db.prune().await?;
    app.runtime.changed();
    Ok(Json(cfg))
}

#[derive(Deserialize)]
pub struct Bot {
    token: String,
}

pub async fn chats(
    Json(bot): Json<Bot>,
) -> Result<Json<std::collections::BTreeMap<String, String>>> {
    let chats = tokio::time::timeout(
        std::time::Duration::from_secs(12),
        crate::delivery::telegram::chats(&bot.token),
    )
    .await
    .map_err(|_| invalid("Telegram 请求超时"))?
    .map_err(|_| invalid("无法获取会话，请检查 Bot Token 和机器人 Webhook 设置"))?;
    Ok(Json(chats))
}
