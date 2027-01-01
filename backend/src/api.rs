use crate::{
    Error, Result, Shared, delivery, internal, invalid,
    store::{Channel, Counts, Edit, Filter, History, Message},
};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, RawQuery, State},
    http::{HeaderMap, Method, StatusCode, header},
};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

pub async fn channels(State(app): State<Shared>) -> Result<Json<Vec<Channel>>> {
    Ok(Json(app.db.channels().await?))
}

pub async fn create(
    State(app): State<Shared>,
    Json(input): Json<Edit>,
) -> Result<(StatusCode, Json<Channel>)> {
    Ok((
        StatusCode::CREATED,
        Json(app.db.save(None, input, app.local_hooks).await?),
    ))
}

pub async fn update(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<Edit>,
) -> Result<Json<Channel>> {
    Ok(Json(app.db.save(Some(id), input, app.local_hooks).await?))
}

pub async fn delete(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn set_default(State(app): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode> {
    app.db.set_default(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn history(State(app): State<Shared>, Query(f): Query<Filter>) -> Result<Json<History>> {
    Ok(Json(app.db.history(f).await?))
}

#[derive(Deserialize)]
pub struct Period {
    edges: String,
}

pub async fn stats(
    State(app): State<Shared>,
    Query(p): Query<Period>,
) -> Result<Json<Vec<Counts>>> {
    // Browser-local midnights include daylight saving transitions.
    let edges = p
        .edges
        .split(',')
        .map(|s| s.parse::<i64>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| invalid("无效的日期"))?;
    if !(2..=32).contains(&edges.len())
        || edges
            .windows(2)
            .any(|w| !(1..=93600).contains(&w[1].saturating_sub(w[0])))
    {
        return Err(invalid("无效的时间范围"));
    }
    Ok(Json(app.db.stats(edges).await?))
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Input {
    title: String,
    #[serde(alias = "desp")]
    description: String,
    content: String,
    channel: Option<String>,
    channels: Option<Vec<String>>,
}

impl Input {
    fn normalize(self) -> Result<(Vec<String>, String, String)> {
        let mut names = match (self.channel, self.channels) {
            (Some(_), Some(_)) => return Err(invalid("请只使用 channel 或 channels 其中一个字段")),
            (Some(s), None) => s.split(',').map(str::to_owned).collect(),
            (None, Some(v)) if v.is_empty() => return Err(invalid("请选择通道")),
            (None, Some(v)) => v,
            (None, None) => Vec::new(),
        };
        if names.len() > 16 {
            return Err(invalid("一次最多发送到 16 个通道"));
        }
        for name in &mut names {
            *name = name.trim().to_owned();
            if name.is_empty() {
                return Err(invalid("通道名称不能为空"));
            }
        }
        names.sort();
        names.dedup();
        let title = self.title.trim().to_owned();
        let content = [self.description, self.content]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if content.is_empty()
            || content.chars().count() > 12000
            || title.chars().count() > 200
            || title.contains('\0')
            || content.contains('\0')
        {
            return Err(invalid("标题最多 200 个字符，正文需为 1 至 12000 个字符"));
        }
        Ok((names, title, content))
    }
}

#[derive(Serialize)]
pub struct Report {
    success: bool,
    results: Vec<Message>,
}

pub async fn send(
    State(app): State<Shared>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Result<(StatusCode, Json<Report>)> {
    let mime = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next());
    let input: Input = match (method, mime) {
        (Method::GET, _) => serde_urlencoded::from_str(query.as_deref().unwrap_or_default())
            .map_err(|_| invalid("查询参数错误"))?,
        (Method::POST, Some("application/json")) => {
            serde_json::from_slice(&body).map_err(|_| invalid("JSON 字段错误"))?
        }
        (Method::POST, Some("application/x-www-form-urlencoded")) => {
            serde_urlencoded::from_bytes(&body).map_err(|_| invalid("表单字段错误"))?
        }
        _ => {
            return Err(Error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "请使用 JSON 或表单",
            ));
        }
    };
    let (names, title, content) = input.normalize()?;
    let permits = app
        .capacity
        .clone()
        .try_acquire_many_owned(names.len().max(1) as u32)
        .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "当前推送较多，请稍后重试"))?;
    // Complete accepted work even when the caller disconnects during delivery.
    let result = tokio::spawn(async move {
        let _permits = permits;
        let jobs = app
            .db
            .reserve(names, title.clone(), content.clone())
            .await?;
        let mut tasks = JoinSet::new();
        for (id, ch) in jobs {
            let (app, title, content) = (app.clone(), title.clone(), content.clone());
            tasks.spawn(async move {
                let error = delivery::send(&ch, &title, &content, app.local_hooks).await;
                app.db.finish(id, error).await
            });
        }
        let mut results = Vec::new();
        let mut failed = false;
        while let Some(item) = tasks.join_next().await {
            match item {
                Ok(Ok(msg)) => results.push(msg),
                _ => failed = true,
            }
        }
        if failed {
            return Err(internal("无法确认投递结果，请检查消息记录"));
        }
        results.sort_by_key(|m| m.id);
        let success = results.iter().all(|m| m.status == "success");
        Ok(Report { success, results })
    })
    .await
    .map_err(|_| internal("推送任务异常"))??;
    let status = if result.success {
        StatusCode::OK
    } else {
        StatusCode::BAD_GATEWAY
    };
    Ok((status, Json(result)))
}
