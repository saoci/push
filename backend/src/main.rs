mod api;
mod auth;
#[cfg(unix)]
mod container;
mod delivery;
mod dns;
mod input;
mod monitor;
mod render;
mod runtime;
mod store;
mod template;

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
    dns: dns::Service,
    auth: auth::Auth,
    github: api::github::Github,
    local_hooks: bool,
    local_monitors: bool,
    probe_slots: Semaphore,
    aliases: Vec<String>,
    capacity: Arc<Semaphore>,
    backup_slots: Arc<Semaphore>,
    runtime: runtime::Runtime,
}
type Shared = Arc<App>;

fn router(state: Shared) -> Router {
    let admin = Router::new()
        .merge(api::dns::routes())
        .route("/session", delete(auth::logout))
        .route("/site", put(api::manage::update_site))
        .route("/backup/export", post(api::backup::export))
        .route("/backup/preview", post(api::backup::preview))
        .route("/backup/import", post(api::backup::restore))
        .route("/tokens", get(api::tokens::list).post(api::tokens::create))
        .route(
            "/tokens/{id}",
            put(api::tokens::update).delete(api::tokens::revoke),
        )
        .route("/tokens/{id}/rotate", post(api::tokens::rotate))
        .route(
            "/templates",
            get(api::templates::list).post(api::templates::create),
        )
        .route(
            "/templates/{id}",
            put(api::templates::update).delete(api::templates::delete),
        )
        .route("/templates/preview", post(api::templates::preview))
        .route("/channels", get(api::channels).post(api::create))
        .route("/channels/{id}", put(api::update).delete(api::delete))
        .route("/channels/{id}/copy", post(api::manage::copy_channel))
        .route("/channels/enabled", put(api::manage::set_channels_enabled))
        .route("/channels/connections", get(api::manage::connections))
        .route("/channels/{id}/default", put(api::set_default))
        .route(
            "/channels/{id}/token",
            post(api::manage::token).delete(api::manage::revoke),
        )
        .route(
            "/push-token",
            get(api::manage::push_token_status)
                .put(api::manage::set_push_token)
                .delete(api::manage::revoke_push_token),
        )
        .route(
            "/settings",
            get(api::manage::settings).put(api::manage::configure),
        )
        .route(
            "/settings/github",
            post(api::github::bind)
                .put(api::github::configure)
                .delete(api::github::unbind),
        )
        .route(
            "/monitors",
            get(api::monitors::list).post(api::monitors::create),
        )
        .route(
            "/status-pages",
            get(api::status_pages::list)
                .post(api::status_pages::create)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/status-pages/{id}",
            get(api::status_pages::detail)
                .put(api::status_pages::update)
                .delete(api::status_pages::delete)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/monitors/summary", get(api::monitors::overview))
        .route("/monitors/preview", post(api::monitors::preview))
        .route("/monitors/{id}/mute", put(api::monitors::mute))
        .route("/monitors/stream", get(api::history::monitor_events))
        .route(
            "/monitors/{id}",
            get(api::monitors::detail)
                .put(api::monitors::update)
                .delete(api::monitors::delete),
        )
        .route("/monitors/{id}/pause", put(api::monitors::pause))
        .route("/monitors/{id}/check", post(api::monitors::check))
        .route("/monitors/{id}/test", post(api::monitors::test))
        .route("/monitors/{id}/rotate", post(api::monitors::rotate))
        .route("/webhooks", get(api::hooks::list).post(api::hooks::create))
        .route("/webhooks/preview", post(api::hooks::preview))
        .route(
            "/webhooks/{id}",
            put(api::hooks::update).delete(api::hooks::delete),
        )
        .route("/webhooks/{id}/rotate", post(api::hooks::rotate))
        .route("/telegram/chats", post(api::manage::chats))
        .route("/send", post(api::push::admin))
        .route("/channels/{id}/test", post(api::push::test))
        .route("/messages", get(api::history).delete(api::history::clear))
        .route(
            "/messages/{id}",
            get(api::history::detail).delete(api::history::remove),
        )
        .route(
            "/messages/{id}/share",
            put(api::history::share).delete(api::history::revoke),
        )
        .route("/batches/{uuid}", get(api::history::batch))
        .route("/batches/{uuid}/retry", post(api::history::retry))
        .route("/message/stream", get(api::history::events))
        .route("/preview", post(api::history::preview))
        .route("/stats", get(api::stats))
        .route("/stats/channels", get(api::history::breakdown))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::admin));

    let mut public = Router::new();
    for name in &state.aliases {
        for path in [format!("/push/{name}"), format!("/push/{name}/")] {
            public = public.route(
                &path,
                get(api::push::compatible).post(api::push::compatible),
            );
        }
    }
    public
        .route("/webhook/{key}", post(api::hooks::receive))
        .route(
            "/api/register_client/{channel}",
            get(delivery::socket::register),
        )
        .route("/push", get(api::push::send).post(api::push::send))
        .route("/api/message/status/{uuid}", get(api::push::status))
        .route("/api/message/{uuid}/retry", post(api::push::retry))
        .nest("/api", admin)
        .route("/api/session", get(auth::session).post(auth::login))
        .route("/api/site", get(api::manage::site))
        .route(
            "/api/auth/github",
            get(api::github::status).post(api::github::login),
        )
        .route(api::github::CALLBACK, get(api::github::callback))
        .route("/message/{link}", get(api::history::page))
        .route("/heartbeat/{key}", post(api::monitors::heartbeat))
        .route("/api/status", get(api::status_pages::default_page))
        .route("/api/status/{slug}", get(api::status_pages::public))
        .route("/status/{slug}", get(api::status_pages::shell))
        .route("/status/{slug}/", get(api::status_pages::shell))
        .route("/healthz", get(health))
        .fallback(fallback)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            runtime::throttle,
        ))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(headers))
        .with_state(state)
}

async fn fallback(State(app): State<Shared>, req: Request) -> Response {
    let name = req.uri().path().trim_start_matches('/');
    if name.ends_with(".send") && !name.contains('/') {
        return api::push::compatible(State(app), req).await.into_response();
    }
    assets(req).await.into_response()
}

async fn health(State(state): State<Shared>) -> Result<&'static str> {
    state.db.check_health().await?;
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
async fn assets(_req: Request) -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        "Run npm ci && npm run build in frontend/ and rebuild Gateway.",
    )
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    #[cfg(unix)]
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--container")) {
        container::initialize()?;
    }
    serve()
}

fn database_url() -> std::result::Result<String, &'static str> {
    let url = env::var("DATABASE_URL").ok().or_else(|| {
        dotenvy::dotenv_iter()
            .ok()?
            .flatten()
            .find_map(|(name, value)| (name == "DATABASE_URL").then_some(value))
    });
    url.filter(|s| !s.trim().is_empty())
        .ok_or("请在环境变量或 .env 中设置 DATABASE_URL")
}

#[tokio::main]
async fn serve() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env::var_os("DATA_DIR").unwrap_or_else(|| "data".into()));
    let port: u16 = env::var("PORT").unwrap_or_else(|_| "3000".into()).parse()?;
    let address = match env::var("BIND_ADDR") {
        Ok(value) => value.parse::<Ipv4Addr>()?,
        Err(env::VarError::NotPresent) => Ipv4Addr::LOCALHOST,
        Err(error) => return Err(error.into()),
    };
    let url = database_url()?;
    let listener = TcpListener::bind((address, port)).await?;
    std::fs::create_dir_all(&dir)?;
    let db = store::Db::open(&url).await.map_err(|err| err.1)?;
    let result = serve_app(listener, &dir, db.clone()).await;
    // Free the schema for an immediate restart even if application setup failed.
    let released = db.release().await.map_err(|e| e.1.into());
    result.and(released)
}

async fn serve_app(
    listener: TcpListener,
    dir: &std::path::Path,
    db: store::Db,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let auth = auth::Auth::load(dir)?;
    let app = App {
        auth,
        db,
        dns: dns::Service::new(dir, env::var("ALLOW_LOCAL_DNS").as_deref() == Ok("1")),
        github: Default::default(),
        aliases: api::compat::aliases(&env::var("PUSH_ALIASES").unwrap_or_default())?,
        local_monitors: env::var("ALLOW_LOCAL_MONITORS").as_deref() == Ok("1"),
        probe_slots: Semaphore::new(16),
        local_hooks: env::var("ALLOW_LOCAL_WEBHOOKS").as_deref() == Ok("1"),
        capacity: Arc::new(Semaphore::new(32)),
        backup_slots: Arc::new(Semaphore::new(2)),
        runtime: runtime::Runtime::with_proxies(&env::var("TRUSTED_PROXIES").unwrap_or_default())?,
    };
    let app = Arc::new(app);
    runtime::start(&app).await.map_err(|e| e.1)?;
    println!(
        "Gateway {} listening on http://{}",
        env!("GATEWAY_VERSION"),
        listener.local_addr()?
    );
    let stop = app.runtime.stop.clone();
    let draining = stop.clone();
    axum::serve(
        listener,
        router(app).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown().await;
        stop.send_replace(true);
    })
    .await?;
    // Workers and detached synchronous sends hold a receiver until their last
    // database update. Idle workers and live streams exit on the shutdown signal.
    draining.closed().await;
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
