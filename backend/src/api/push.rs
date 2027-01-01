use crate::{
    Error, Result, Shared,
    auth::{self, Scope},
    input::{Input, Plan},
    internal, invalid, runtime,
    store::Message,
};
use axum::{
    Json,
    body::Bytes,
    extract::{FromRequest, Path, Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::json;
use tokio::task::JoinSet;

#[derive(Serialize)]
pub struct Report {
    pub success: bool,
    pub uuid: String,
    pub results: Vec<Message>,
}

pub type Reply = (StatusCode, Json<Report>);

async fn parse(app: &Shared, req: Request, legacy: bool) -> Result<Input> {
    let (parts, body) = req.into_parts();
    if parts.method == Method::GET {
        return serde_urlencoded::from_str(parts.uri.query().unwrap_or_default())
            .map_err(|_| invalid("查询参数错误"));
    }
    if parts.method != Method::POST {
        return Err(Error(StatusCode::METHOD_NOT_ALLOWED, "请使用 GET 或 POST"));
    }
    let mime = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let bytes = Bytes::from_request(Request::from_parts(parts, body), app)
        .await
        .map_err(|_| Error(StatusCode::PAYLOAD_TOO_LARGE, "请求体过大"))?;
    match mime.as_str() {
        "application/json" if legacy => {
            let mut fields: serde_json::Map<String, serde_json::Value> =
                serde_json::from_slice(&bytes).map_err(|_| invalid("JSON 字段错误"))?;
            fields.retain(|name, value| {
                !value.is_null()
                    && matches!(
                        name.as_str(),
                        "title"
                            | "content"
                            | "description"
                            | "desp"
                            | "short"
                            | "url"
                            | "to"
                            | "openid"
                            | "channel"
                            | "channels"
                            | "token"
                            | "async"
                            | "render_mode"
                            | "format"
                    )
            });
            serde_json::from_value(fields.into()).map_err(|_| invalid("JSON 字段错误"))
        }
        "application/json" => serde_json::from_slice(&bytes).map_err(|_| invalid("JSON 字段错误")),
        "application/x-www-form-urlencoded" => {
            serde_urlencoded::from_bytes(&bytes).map_err(|_| invalid("表单字段错误"))
        }
        _ => Err(Error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "请使用 JSON 或表单",
        )),
    }
}

pub async fn admin(State(app): State<Shared>, req: Request) -> Result<Reply> {
    let input = parse(&app, req, false).await?;
    dispatch(app, Scope::All, input.normalize(false)?).await
}

pub async fn send(State(app): State<Shared>, req: Request) -> Result<Reply> {
    let scope = auth::authorize(&app, auth::credential(req.headers()).ok_or(auth::DENIED)?)?;
    let input = parse(&app, req, false).await?;
    if input.token.is_some() {
        return Err(invalid("请仅在 Authorization 请求头传递令牌"));
    }
    dispatch(app, scope, input.normalize(false)?).await
}

pub async fn compatible(State(app): State<Shared>, req: Request) -> Result<Response> {
    let path = req
        .uri()
        .path()
        .strip_prefix('/')
        .and_then(|p| p.strip_suffix(".send"));
    let key = path
        .or_else(|| auth::credential(req.headers()))
        .map(str::to_owned)
        .or_else(|| {
            req.uri()
                .query()
                .and_then(|q| {
                    serde_urlencoded::from_str::<std::collections::HashMap<String, String>>(q).ok()
                })?
                .remove("token")
        });
    let mut input = parse(&app, req, true).await?;
    let key = key.or(input.token.take()).ok_or(auth::DENIED)?;
    let scope = auth::authorize(&app, &key)?;
    if input.content.is_empty()
        && input.desp.is_empty()
        && input.description.is_empty()
        && input.short.is_empty()
    {
        input.content = std::mem::take(&mut input.title)
    }
    let (status, Json(r)) = dispatch(app, scope, input.normalize(true)?).await?;
    let code = if r.success { 0 } else { 1 };
    let status = if r.success { StatusCode::OK } else { status };
    Ok((
        status,
        Json(json!({
            "code":code, "errno":code, "success":r.success,
            "message":if r.success { "" } else { "部分通道投递失败" },
            "uuid":r.uuid, "data":{"pushid":r.uuid}, "results":r.results
        })),
    )
        .into_response())
}

pub async fn test(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Reply> {
    let input = Input {
        title: "Push 通道测试".into(),
        content: "连接正常，这是一条测试消息。".into(),
        ..Default::default()
    };
    dispatch(app, Scope::Fixed(id), input.normalize(false)?).await
}

pub async fn dispatch(app: Shared, scope: Scope, plan: Plan) -> Result<Reply> {
    // Finish accepted requests even after the HTTP caller disconnects.
    let guard = app.runtime.stop.subscribe();
    if *guard.borrow() {
        return Err(Error(StatusCode::SERVICE_UNAVAILABLE, "服务正在关闭"));
    }
    let scoped = matches!(&scope, Scope::Channel(_));
    let (status, Json(mut report)) = tokio::spawn(async move {
        let _guard = guard;
        let queued = plan.queued;
        let batch = app.db.reserve(scope, plan, app.capacity.clone()).await?;
        app.runtime.changed();
        if queued {
            app.runtime.wake.notify_waiters();
            let results = batch.jobs.into_iter().map(|j| j.message).collect();
            return Ok((
                StatusCode::ACCEPTED,
                Json(Report {
                    success: true,
                    uuid: batch.uuid,
                    results,
                }),
            ));
        }
        let _permits = batch.permits;
        let mut tasks = JoinSet::new();
        for job in batch.jobs {
            let state = app.clone();
            tasks.spawn(async move { runtime::execute(&state, job).await });
        }
        let mut results = Vec::new();
        let mut failed = false;
        while let Some(item) = tasks.join_next().await {
            match item {
                Ok(Ok(m)) => results.push(m),
                _ => failed = true,
            }
        }
        if failed {
            return Err(internal("无法确认投递结果，请检查消息记录"));
        }
        results.sort_by_key(|m| m.id);
        let success = results.iter().all(|m| m.status == "success");
        let status = if success {
            StatusCode::OK
        } else {
            StatusCode::BAD_GATEWAY
        };
        Ok((
            status,
            Json(Report {
                success,
                uuid: batch.uuid,
                results,
            }),
        ))
    })
    .await
    .map_err(|_| internal("推送任务异常"))??;
    // Group-member recipients are administrator configuration.
    if scoped {
        for message in &mut report.results {
            message.body.to.clear();
        }
    }
    Ok((status, Json(report)))
}

pub async fn retry(
    State(app): State<Shared>,
    Path(uuid): Path<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>)> {
    let scope = auth::authorize(&app, auth::credential(&headers).ok_or(auth::DENIED)?)?;
    if !body.is_empty() || uuid::Uuid::parse_str(&uuid).is_err() {
        return Err(invalid("请提供批次 UUID，重试不接受请求体"));
    }
    let guard = app.runtime.stop.subscribe();
    if *guard.borrow() {
        return Err(Error(StatusCode::SERVICE_UNAVAILABLE, "服务正在关闭"));
    }
    let (uuid, count) = app.db.retry(scope, uuid).await?;
    app.runtime.changed();
    app.runtime.wake.notify_waiters();
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"success":true,"uuid":uuid,"count":count})),
    ))
}

pub async fn status(
    State(app): State<Shared>,
    Path(uuid): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Json<serde_json::Value>> {
    let scope = auth::authorize(&app, auth::credential(&headers).ok_or(auth::DENIED)?)?;
    let report = app.db.status(scope, uuid.clone()).await?;
    let mut status = if report.removed_failed > 0 { 3 } else { 2 };
    for m in &report.items {
        if m.status == "queued" {
            status = 4;
            break;
        }
        if m.status == "pending" {
            status = 1
        }
        if m.status == "failed" && status == 2 {
            status = 3
        }
    }
    let results = report
        .items
        .iter()
        .map(|m| {
            json!({"id":m.id,"channel":m.channel,"status":m.status,"error":m.error,
            "failure_kind":m.failure_kind,"retry_uuid":m.retry_uuid})
        })
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"success":true,"status":status,"uuid":uuid,"results":results,
            "removed":report.removed,"removed_failed":report.removed_failed}),
    ))
}
