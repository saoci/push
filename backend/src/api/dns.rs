//! This router is mounted inside the existing administrator middleware.
use crate::{
    Error, Result, Shared,
    dns::{self, accounts, records::Mutation},
    invalid,
    store::dns as db,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Path, Query, Request, State},
    http::StatusCode,
    routing::{get, post, put},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/dns", get(index))
        .route("/dns/accounts", post(create))
        .route("/dns/accounts/verify", post(verify))
        .route("/dns/accounts/{id}", put(update).delete(remove))
        .route("/dns/accounts/{id}/sync", post(sync))
        .route("/dns/zones/{id}", put(group))
        .route("/dns/zones/{id}/records", get(records))
        .route(
            "/dns/zones/{id}/changes",
            post(change).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/dns/changes", get(history))
}

// Serde's standard rejection can include part of the offending credential.
struct Body<T>(T);
impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = Error;
    async fn from_request(request: Request, state: &S) -> Result<Self> {
        Json::from_request(request, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|e| {
                if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    Error(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "DNS 请求内容过大，请拆分后提交",
                    )
                } else {
                    invalid("请检查 DNS 请求格式和字段")
                }
            })
    }
}

async fn index(State(app): State<Shared>) -> Result<Json<accounts::Index>> {
    Ok(Json(accounts::index(&app).await?))
}

async fn verify(
    State(app): State<Shared>,
    Body(input): Body<accounts::Verify>,
) -> Result<Json<Value>> {
    Ok(Json(json!({"count": accounts::verify(&app, input).await?})))
}

async fn create(
    State(app): State<Shared>,
    Body(input): Body<accounts::Save>,
) -> Result<(StatusCode, Json<db::Account>)> {
    Ok((
        StatusCode::CREATED,
        Json(accounts::save(&app, None, input).await?),
    ))
}

async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Body(input): Body<accounts::Save>,
) -> Result<Json<db::Account>> {
    Ok(Json(accounts::save(&app, Some(id), input).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    revision: i64,
}

async fn remove(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Body(input): Body<Revision>,
) -> Result<StatusCode> {
    accounts::remove(&app, id, input.revision).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sync(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Value>> {
    Ok(Json(json!({"count": accounts::sync(&app, id).await?})))
}

async fn group(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Body(input): Body<accounts::Group>,
) -> Result<StatusCode> {
    accounts::group(&app, id, input).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn records(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<dns::RecordPage>> {
    Ok(Json(dns::read(&app, id).await?))
}

async fn change(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Body(input): Body<Mutation>,
) -> Result<Json<dns::Report>> {
    Ok(Json(dns::change(&app, id, input).await?))
}

async fn history(
    State(app): State<Shared>,
    Query(filter): Query<db::Filter>,
) -> Result<Json<Value>> {
    Ok(Json(
        app.db
            .read(async |tx| db::history(tx, &filter).await)
            .await?,
    ))
}
