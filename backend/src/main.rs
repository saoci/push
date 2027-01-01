mod api;
mod auth;
mod delivery;
mod store;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use serde_json::json;
use std::{env, net::Ipv4Addr, path::PathBuf, sync::Arc};
use tokio::{net::TcpListener, sync::Semaphore};

#[derive(Debug)]
struct Error(StatusCode, &'static str);
type Result<T> = std::result::Result<T, Error>;

fn invalid(reason: &'static str) -> Error {
    Error(StatusCode::BAD_REQUEST, reason)
}
fn internal(reason: &'static str) -> Error {
    Error(StatusCode::INTERNAL_SERVER_ERROR, reason)
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"success": false, "message": self.1}))).into_response()
    }
}

struct App {
    db: store::Db,
    auth: auth::Auth,
    local_hooks: bool,
    capacity: Arc<Semaphore>,
}
type Shared = Arc<App>;

fn router(state: Shared) -> Router {
    let admin = Router::new()
        .route("/session", delete(auth::logout))
        .route("/channels", get(api::channels).post(api::create))
        .route("/channels/{id}", put(api::update).delete(api::delete))
        .route("/channels/{id}/default", put(api::set_default))
        .route("/send", post(api::send))
        .route("/messages", get(api::history))
        .route("/stats", get(api::stats))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::admin));

    let push = Router::new()
        .route("/push", get(api::send).post(api::send))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::sender));

    Router::new()
        .merge(push)
        .nest("/api", admin)
        .route("/api/session", get(auth::session).post(auth::login))
        .route("/healthz", get(health))
        .fallback(assets)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(headers))
        .with_state(state)
}

async fn health(State(state): State<Shared>) -> Result<&'static str> {
    state
        .db
        .run(|db| Ok(db.query_row("SELECT 1", [], |_| Ok(()))?))
        .await?;
    Ok("ok")
}

async fn headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY, "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'".parse().unwrap());
    resp
}

#[cfg(web_assets)]
async fn assets(req: Request) -> Response {
    use include_dir::{Dir, include_dir};
    static WEB: Dir = include_dir!("$CARGO_MANIFEST_DIR/../frontend/dist");
    if req.method() != "GET" && req.method() != "HEAD" {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let Some(file) = WEB.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match file.path().extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, mime)], file.contents()).into_response()
}

#[cfg(not(web_assets))]
async fn assets() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        "Run npm ci && npm run build in frontend/ and rebuild Push.",
    )
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let auth = auth::Auth::new(
        env::var("ADMIN_TOKEN").map_err(|_| "Set ADMIN_TOKEN before starting Push")?,
        env::var("PUSH_TOKEN").map_err(|_| "Set PUSH_TOKEN before starting Push")?,
    )?;
    let dir = PathBuf::from(env::var_os("DATA_DIR").unwrap_or_else(|| "data".into()));
    let port: u16 = env::var("PORT").unwrap_or_else(|_| "3000".into()).parse()?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    std::fs::create_dir_all(&dir)?;
    let db = store::Db::open(dir.join("push.db")).await?;
    let app = App {
        auth,
        db,
        local_hooks: env::var("ALLOW_LOCAL_WEBHOOKS").as_deref() == Ok("1"),
        capacity: Arc::new(Semaphore::new(32)),
    };
    println!(
        "Push {} listening on http://{}",
        env!("CARGO_PKG_VERSION"),
        listener.local_addr()?
    );
    axum::serve(listener, router(Arc::new(app)))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests;
