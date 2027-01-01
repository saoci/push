use super::*;
use crate::store::tokens::{Policy, Token};
use serde_json::{Value, json};

pub async fn list(State(app): State<Shared>) -> Result<Json<Vec<Token>>> {
    Ok(Json(app.db.named_tokens().await?))
}

pub async fn create(
    State(app): State<Shared>,
    Json(policy): Json<Policy>,
) -> Result<(StatusCode, Json<Value>)> {
    let (id, token) = app.db.create_token(policy).await?;
    Ok((StatusCode::CREATED, Json(json!({"id":id, "token":token}))))
}

pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(policy): Json<Policy>,
) -> Result<StatusCode> {
    app.db.edit_token(id, policy).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn rotate(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Value>> {
    Ok(Json(json!({"token": app.db.rotate_token(id).await?})))
}

pub async fn revoke(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.revoke_token(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
