use super::*;
use crate::store::monitors::pages::{self, Page};
use axum::response::IntoResponse;
use serde_json::Value;

pub async fn list(State(app): State<Shared>) -> Result<Json<Vec<Value>>> {
    Ok(Json(app.db.read(async |db| pages::list(db).await).await?))
}

pub async fn detail(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Json<Page>> {
    Ok(Json(
        app.db
            .read(async move |db| pages::detail(db, id).await)
            .await?,
    ))
}

async fn save(app: Shared, id: Option<i64>, page: Page) -> Result<Json<Page>> {
    let saved = app
        .db
        .run(async move |db| pages::save(db, id, page).await)
        .await?;
    app.runtime.monitor_changed();
    Ok(Json(saved))
}

pub async fn create(
    State(app): State<Shared>,
    Json(page): Json<Page>,
) -> Result<(StatusCode, Json<Page>)> {
    Ok((StatusCode::CREATED, save(app, None, page).await?))
}

pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(page): Json<Page>,
) -> Result<Json<Page>> {
    save(app, Some(id), page).await
}

#[derive(Deserialize)]
pub struct Delete {
    revision: Option<i64>,
}

pub async fn delete(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Query(input): Query<Delete>,
) -> Result<StatusCode> {
    let revision = input
        .revision
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid("请使用正确的状态页版本"))?;
    app.db
        .run(async move |db| pages::delete(db, id, revision).await)
        .await?;
    app.runtime.monitor_changed();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn default_page(State(app): State<Shared>) -> Result<Json<Value>> {
    Ok(Json(
        app.db
            .read(async move |db| pages::public(db, "").await)
            .await?,
    ))
}

pub async fn public(State(app): State<Shared>, Path(slug): Path<String>) -> Result<Json<Value>> {
    Ok(Json(
        app.db
            .read(async move |db| pages::public(db, &slug).await)
            .await?,
    ))
}

// Direct links and crawlers should see a 404 for unpublished pages. Use
// the same public shell so a browser can also offer a retry after publishing.
pub async fn shell(
    State(app): State<Shared>,
    Path(slug): Path<String>,
    mut req: axum::extract::Request,
) -> Result<axum::response::Response> {
    let published = app
        .db
        .read(async move |db| pages::published(db, &slug).await)
        .await?;
    *req.uri_mut() = axum::http::Uri::from_static("/status");
    let mut response = crate::assets(req).await.into_response();
    if !published {
        *response.status_mut() = StatusCode::NOT_FOUND;
    }
    Ok(response)
}
