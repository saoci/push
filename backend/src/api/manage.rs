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
pub struct TokenInput {
    token: String,
}

pub async fn chats(
    Json(bot): Json<TokenInput>,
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

pub async fn push_token_status(State(app): State<Shared>) -> Result<Json<serde_json::Value>> {
    let enabled: bool = app
        .db
        .run(|db| {
            Ok(
                db.query_row("SELECT EXISTS(SELECT 1 FROM push_token)", [], |row| {
                    row.get(0)
                })?,
            )
        })
        .await?;
    Ok(Json(serde_json::json!({"enabled":enabled})))
}

pub async fn set_push_token(
    State(app): State<Shared>,
    Json(input): Json<TokenInput>,
) -> Result<StatusCode> {
    if !auth::push_key(&input.token) {
        return Err(invalid("推送令牌格式错误"));
    }
    let hash = auth::digest(&input.token);
    app.db
        .run(move |db| {
            db.execute(
                "INSERT OR REPLACE INTO push_token(id,hash) VALUES(1,?)",
                [hash],
            )?;
            Ok(())
        })
        .await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn revoke_push_token(State(app): State<Shared>) -> Result<StatusCode> {
    app.db
        .run(|db| {
            db.execute("DELETE FROM push_token", [])?;
            Ok(())
        })
        .await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}
