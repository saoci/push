use super::*;
use crate::{
    auth,
    store::{Settings, SiteInfo},
};

pub async fn site(State(app): State<Shared>) -> Result<Json<SiteInfo>> {
    Ok(Json(app.db.site().await?))
}

pub async fn update_site(
    State(app): State<Shared>,
    Json(info): Json<SiteInfo>,
) -> Result<Json<SiteInfo>> {
    Ok(Json(app.db.update_site(info).await?))
}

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
    Json(cfg): Json<Settings<Option<u32>>>,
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
        .read(async |db| {
            Ok(db
                .query_one("SELECT EXISTS(SELECT 1 FROM push_token)", &[])
                .await?
                .try_get(0)?)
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
        .run(async move |db| {
            db.execute(
                "INSERT INTO push_token(id,hash) VALUES(1,$1)
                 ON CONFLICT (id) DO UPDATE SET hash=excluded.hash",
                &[&hash],
            )
            .await?;
            Ok(())
        })
        .await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn revoke_push_token(State(app): State<Shared>) -> Result<StatusCode> {
    app.db
        .run(async |db| {
            db.execute("DELETE FROM push_token", &[]).await?;
            Ok(())
        })
        .await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyInput {
    name: String,
}

pub async fn copy_channel(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<CopyInput>,
) -> Result<(StatusCode, Json<serde_json::Value>)> {
    let (copy, key) = app.db.copy_channel(id, input.name, app.local_hooks).await?;
    app.runtime.changed();
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "id":copy.id, "name":copy.name, "connection_key":key
        })),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToggleInput {
    ids: Vec<i64>,
    enabled: bool,
}

pub async fn set_channels_enabled(
    State(app): State<Shared>,
    Json(input): Json<ToggleInput>,
) -> Result<Json<serde_json::Value>> {
    let changed = app
        .db
        .set_channels_enabled(input.ids, input.enabled, app.local_hooks)
        .await?;
    // Close sockets only after the whole transaction committed.
    if !input.enabled {
        for &id in &changed {
            app.runtime.clients.disable(id);
        }
    }
    if !changed.is_empty() {
        app.runtime.changed();
    }
    Ok(Json(serde_json::json!({"changed":changed})))
}

pub async fn connections(
    State(app): State<Shared>,
) -> Result<Json<Vec<crate::delivery::socket::Connection>>> {
    let ids = app.db.websocket_ids().await?;
    Ok(Json(app.runtime.clients.connections(ids)))
}
