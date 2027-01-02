use super::*;
use axum::response::{IntoResponse, Response};

pub async fn fallback(State(app): State<Shared>, req: Request) -> Response {
    let name = req.uri().path().trim_start_matches('/');
    if name.ends_with(".send") && !name.contains('/') {
        return push::compatible(State(app), req).await.into_response();
    }
    assets(req)
}

pub async fn health(State(state): State<Shared>) -> Result<&'static str> {
    state.db.check_health().await?;
    Ok("ok")
}

#[cfg(web_assets)]
pub(super) fn assets(req: Request) -> Response {
    use axum::http::header;
    use include_dir::{Dir, include_dir};
    static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/../frontend/dist");
    if req.method() != "GET" && req.method() != "HEAD" {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = req.uri().path().trim_start_matches('/');
    let path = if matches!(path, "" | "status" | "status/") {
        "index.html"
    } else {
        path
    };
    let Some(file) = WEB.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match file.path().extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, mime)], file.contents()).into_response()
}

#[cfg(not(web_assets))]
pub(super) fn assets(_req: Request) -> Response {
    (
        StatusCode::NOT_FOUND,
        "Run npm ci && npm run build in frontend/ and rebuild Gateway.",
    )
        .into_response()
}
