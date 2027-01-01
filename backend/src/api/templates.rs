use super::*;
pub use crate::store::templates::Template;
use crate::{
    store::templates::{self, Entry},
    template::Vars,
};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    template: Value,
    #[serde(default)]
    variables: Vars,
}

pub async fn preview(Json(input): Json<Preview>) -> Result<Json<Value>> {
    Ok(Json(
        json!({"message":templates::preview(&input.template,&input.variables)?}),
    ))
}

pub async fn list(State(app): State<Shared>) -> Result<Json<Vec<Entry>>> {
    Ok(Json(app.db.templates().await?))
}

pub async fn create(
    State(app): State<Shared>,
    Json(input): Json<Template>,
) -> Result<(StatusCode, Json<Entry>)> {
    let saved = app.db.save_template(None, input).await?;
    app.runtime.changed();
    Ok((StatusCode::CREATED, Json(saved)))
}

pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<Template>,
) -> Result<Json<Entry>> {
    let saved = app.db.save_template(Some(id), input).await?;
    app.runtime.changed();
    Ok(Json(saved))
}

pub async fn delete(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.delete_template(id).await?;
    app.runtime.changed();
    Ok(StatusCode::NO_CONTENT)
}
