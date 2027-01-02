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
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::json;
use tokio::task::JoinSet;

#[derive(Serialize)]
pub struct Report {
    pub success: bool,
    pub uuid: String,
    pub persisted: bool,
    pub queryable: bool,
    pub replayed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<&'static str>,
    pub results: Vec<Message>,
}

pub type Reply = (StatusCode, Json<Report>);

pub fn idempotency_key(headers: &HeaderMap) -> Result<Option<String>> {
    let mut keys = headers.get_all("idempotency-key").iter();
    let Some(key) = keys.next() else {
        return Ok(None);
    };
    if keys.next().is_some()
        || !(1..=128).contains(&key.len())
        || !key.as_bytes().iter().all(u8::is_ascii_graphic)
        || key.as_bytes().contains(&b',')
    {
        return Err(invalid(
            "Idempotency-Key 仅接受单个 1 至 128 位可见 ASCII 字符串，不含空格和逗号",
        ));
    }
    Ok(Some(
        key.to_str()
            .map_err(|_| invalid("Idempotency-Key 格式错误"))?
            .to_owned(),
    ))
}

async fn parse(app: &Shared, req: Request) -> Result<Input> {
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
    let key = idempotency_key(req.headers())?;
    let mut plan = parse(&app, req).await?.normalize(false)?;
    plan.idempotency = key;
    dispatch(app, Scope::All, plan).await
}

pub async fn send(State(app): State<Shared>, req: Request) -> Result<Reply> {
    let scope = auth::authorize(&app, auth::credential(req.headers()).ok_or(auth::DENIED)?)?;
    let key = idempotency_key(req.headers())?;
    let input = parse(&app, req).await?;
    if input.token.is_some() {
        return Err(invalid("请仅在 Authorization 请求头传递令牌"));
    }
    let mut plan = input.normalize(false)?;
    plan.idempotency = key;
    dispatch(app, scope, plan).await
}

pub async fn compatible(State(app): State<Shared>, req: Request) -> Result<Response> {
    let key = idempotency_key(req.headers())?;
    let (scope, input) = super::compat::parse(&app, req).await?;
    let mut plan = input.normalize(true)?;
    plan.idempotency = key;
    let (status, Json(r)) = dispatch(app, scope, plan).await?;
    let code = if r.success { 0 } else { 1 };
    let status = if r.success { StatusCode::OK } else { status };
    Ok((
        status,
        Json(json!({
            "code":code, "errno":code, "success":r.success,
            "message":r.message.unwrap_or(if r.success { "" } else { "部分通道投递失败" }),
            "uuid":r.uuid, "persisted":r.persisted, "queryable":r.queryable, "replayed":r.replayed, "data":{"pushid":r.uuid}, "results":r.results
        })),
    )
        .into_response())
}

pub async fn test(State(app): State<Shared>, Path(id): Path<i64>) -> Result<Reply> {
    let input = Input {
        title: "Gateway 通道测试".into(),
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
    tokio::spawn(async move {
        let _guard = guard;
        let queued = plan.queued;
        let batch = app.db.reserve(scope, plan, app.capacity.clone()).await?;
        let replayed = batch.replay.is_some();
        let mut results = if let Some(items) = batch.replay {
            items
        } else {
            app.runtime.changed();
            if queued {
                app.runtime.wake.notify_waiters();
                batch.jobs.into_iter().map(|j| j.message).collect()
            } else {
                let _permits = batch.permits;
                let mut tasks = JoinSet::new();
                for (position, job) in batch.jobs.into_iter().enumerate() {
                    let state = app.clone();
                    tasks.spawn(async move { (position, runtime::execute(&state, job).await) });
                }
                let mut results = Vec::new();
                let mut failed = false;
                while let Some(item) = tasks.join_next().await {
                    match item {
                        Ok((position, Ok(m))) => results.push((position, m)),
                        _ => failed = true,
                    }
                }
                if failed {
                    return Err(internal("无法确认投递结果，请检查消息记录"));
                }
                // Unrecorded messages have id 0. Keep their original fanout order too.
                results.sort_by_key(|(position, _)| *position);
                results.into_iter().map(|(_, m)| m).collect()
            }
        };

        // Group-member recipients are administrator configuration.
        if batch.grant.private {
            for message in &mut results {
                message.body.to.clear();
            }
        }
        // A send-only token must not poll an asynchronous outcome by replaying the key.
        let acceptance_only = replayed && queued && !batch.grant.can_status;
        let success = !results.is_empty()
            && (acceptance_only || results.iter().all(|m| m.status != "failed"));
        let status = if results.is_empty() {
            StatusCode::GONE
        } else if acceptance_only
            || results
                .iter()
                .any(|m| matches!(m.status.as_str(), "pending" | "queued"))
        {
            StatusCode::ACCEPTED
        } else if success {
            StatusCode::OK
        } else {
            StatusCode::BAD_GATEWAY
        };
        let persisted = !results.is_empty() && results.iter().all(|m| m.id != 0);
        let queryable = persisted && batch.grant.can_status;
        if replayed && !queryable {
            results.clear();
        }
        Ok((
            status,
            Json(Report {
                success,
                persisted,
                queryable,
                replayed,
                message: (status == StatusCode::GONE)
                    .then_some("原批次记录已删除或不完整，未重复投递"),
                uuid: batch.uuid,
                results,
            }),
        ))
    })
    .await
    .map_err(|_| internal("推送任务异常"))?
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
            "failure_kind":m.failure_kind,"retry_uuid":m.retry_uuid,"retry_of":m.retry_of,
            "duration_ms":m.duration_ms,"completed_at":m.completed_at,"diagnostic":m.diagnostic})
        })
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"success":true,"status":status,"uuid":uuid,"results":results,
            "removed":report.removed,"removed_failed":report.removed_failed}),
    ))
}
