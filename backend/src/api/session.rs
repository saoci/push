use super::*;
use crate::{Error, auth};
use axum::{
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub async fn login(State(app): State<Shared>, headers: HeaderMap) -> Result<Response> {
    if !app.db.login_methods(false).await?.token_login {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "密码登录已关闭，请使用 GitHub 登录",
        ));
    }
    let secure = headers
        .get(header::ORIGIN)
        .is_some_and(|v| v.as_bytes().starts_with(b"https://"));
    let cookie = app.auth.login(&headers, secure)?;
    Ok(([(header::SET_COOKIE, cookie)], session_info()).into_response())
}

pub async fn logout(State(app): State<Shared>, headers: HeaderMap) -> Result<Response> {
    app.auth.revoke(auth::session_id(&headers)?);
    Ok((
        [(
            header::SET_COOKIE,
            "gateway_sid=; Path=/api; SameSite=Strict; HttpOnly; Max-Age=0",
        )],
        StatusCode::NO_CONTENT,
    )
        .into_response())
}

fn session_info() -> Json<Value> {
    Json(json!({"version":env!("GATEWAY_VERSION")}))
}

pub async fn status(State(app): State<Shared>, headers: HeaderMap) -> Response {
    if auth::verify(&app, &headers).is_ok() {
        session_info().into_response()
    } else {
        StatusCode::NO_CONTENT.into_response()
    }
}
