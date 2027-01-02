use super::*;
use std::collections::HashSet;

const MISSING_PAGE: Error = Error(StatusCode::NOT_FOUND, "状态页不存在");
const MAX_TIME: i64 = 253402300799;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Announcement {
    title: String,
    content: String,
    start: Option<i64>,
    end: Option<i64>,
}

impl Announcement {
    fn visible(&self, at: i64) -> bool {
        self.start.is_none_or(|s| s <= at) && self.end.is_none_or(|e| at < e)
    }

    fn validate(&mut self) -> Result<()> {
        self.title = self.title.trim().into();
        self.content = self.content.trim().into();
        if !valid_name(&self.title)
            || !(1..=2000).contains(&self.content.chars().count())
            || self
                .content
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(invalid(
                "公告标题应为 1 至 80 个字符，正文应为 1 至 2000 个字符",
            ));
        }
        if [self.start, self.end]
            .into_iter()
            .flatten()
            .any(|v| !(0..=MAX_TIME).contains(&v))
            || matches!((self.start,self.end),(Some(start), Some(end)) if start>=end)
        {
            return Err(invalid("请填写有效的公告时间，结束时间应晚于开始时间"));
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Service {
    monitor_id: i64,
    name: String,
    #[serde(default)]
    group: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    #[serde(skip_deserializing)]
    id: i64,
    revision: Option<i64>,
    slug: String,
    title: String,
    logo: String,
    published: bool,
    services: Vec<Service>,
    announcements: Vec<Announcement>,
}

fn valid_name(value: &str) -> bool {
    (1..=80).contains(&value.chars().count()) && !value.chars().any(char::is_control)
}

impl Page {
    fn validate(&mut self, id: Option<i64>) -> Result<()> {
        if id.is_some() != self.revision.is_some() || self.revision.is_some_and(|r| r <= 0) {
            return Err(invalid("请使用正确的状态页版本"));
        }
        if id == Some(1) {
            if !self.slug.is_empty() || !self.published {
                return Err(invalid("默认状态页的地址和发布状态不可修改"));
            }
        } else if !(1..=48).contains(&self.slug.len())
            || self.slug.starts_with('-')
            || self.slug.ends_with('-')
            || !self
                .slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(invalid(
                "短名称应为 1 至 48 位小写字母、数字或短横线，首尾不能用短横线",
            ));
        }
        self.title = self.title.trim().into();
        if !valid_name(&self.title) {
            return Err(invalid("状态页标题应为 1 至 80 个字符"));
        }
        settings::validate_logo(&self.logo)?;
        if self.announcements.len() > 20 {
            return Err(invalid("每个状态页最多添加 20 条公告"));
        }
        for announcement in &mut self.announcements {
            announcement.validate()?;
        }
        let mut seen = HashSet::new();
        for service in &mut self.services {
            if !seen.insert(service.monitor_id) {
                return Err(invalid("同一个监控不能重复添加到本页"));
            }
            service.name = service.name.trim().into();
            service.group = service.group.trim().into();
            if !valid_name(&service.name)
                || service.group.chars().count() > 60
                || service.group.chars().any(char::is_control)
            {
                return Err(invalid("公开名称应为 1 至 80 个字符，分组最多 60 个字符"));
            }
        }
        Ok(())
    }
}

fn announcements(raw: &str) -> Result<Vec<Announcement>> {
    serde_json::from_str(raw).map_err(|_| internal("无法读取状态页公告"))
}

pub async fn list(db: &Transaction<'_>) -> Result<Vec<Value>> {
    db.query(
        "SELECT id,revision,slug,title,published,announcements,
         (SELECT count(*) FROM status_page_services WHERE page_id=p.id)
         FROM status_pages p ORDER BY id",
        &[],
    )
    .await?
    .iter()
    .map(|r| {
        Ok(json!({
            "id": r.try_get::<_, i64>(0)?,
            "revision": r.try_get::<_, i64>(1)?,
            "slug": r.try_get::<_, String>(2)?,
            "title": r.try_get::<_, String>(3)?,
            "published": r.try_get::<_, bool>(4)?,
            "announcement_count": announcements(r.try_get(5)?)?.len(),
            "service_count": r.try_get::<_, i64>(6)?,
        }))
    })
    .collect()
}

pub async fn detail(db: &Transaction<'_>, id: i64) -> Result<Page> {
    let r = db
        .query_opt(
            "SELECT revision,slug,title,logo,published,announcements FROM status_pages WHERE id=$1",
            &[&id],
        )
        .await?
        .ok_or(MISSING_PAGE)?;
    let services = db
        .query(
            "SELECT monitor_id,name,group_name FROM status_page_services
         WHERE page_id=$1 ORDER BY position",
            &[&id],
        )
        .await?
        .iter()
        .map(|r| {
            Ok(Service {
                monitor_id: r.try_get(0)?,
                name: r.try_get(1)?,
                group: r.try_get(2)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Page {
        id,
        revision: Some(r.try_get(0)?),
        slug: r.try_get(1)?,
        title: r.try_get(2)?,
        logo: r.try_get(3)?,
        published: r.try_get(4)?,
        announcements: announcements(r.try_get(5)?)?,
        services,
    })
}

async fn check_revision(db: &Transaction<'_>, id: i64, changed: u64) -> Result<()> {
    if changed != 0 {
        return Ok(());
    }
    if db
        .query_opt("SELECT 1 FROM status_pages WHERE id=$1", &[&id])
        .await?
        .is_none()
    {
        return Err(MISSING_PAGE);
    }
    Err(Error(StatusCode::CONFLICT, "状态页已更改，请刷新后重试"))
}

pub async fn save(db: &Transaction<'_>, id: Option<i64>, mut page: Page) -> Result<Page> {
    page.validate(id)?;
    let raw = encode(&page.announcements)?;
    if db
        .query_opt(
            "SELECT 1 FROM status_pages WHERE slug=$1 AND id IS DISTINCT FROM $2",
            &[&page.slug, &id],
        )
        .await?
        .is_some()
    {
        return Err(Error(StatusCode::CONFLICT, "状态页短名称已被使用"));
    }
    let id = if let Some(id) = id {
        let changed = db
            .execute(
                "UPDATE status_pages SET slug=$1,title=$2,logo=$3,published=$4,announcements=$5,
             revision=revision+1 WHERE id=$6 AND revision=$7",
                &[
                    &page.slug,
                    &page.title,
                    &page.logo,
                    &page.published,
                    &raw,
                    &id,
                    &page.revision,
                ],
            )
            .await?;
        check_revision(db, id, changed).await?;
        db.execute("DELETE FROM status_page_services WHERE page_id=$1", &[&id])
            .await?;
        id
    } else {
        db.query_one(
            "INSERT INTO status_pages(slug,title,logo,published,announcements) VALUES($1,$2,$3,$4,$5)
             RETURNING id",
            &[&page.slug,&page.title,&page.logo,&page.published,&raw],
        ).await?.try_get(0)?
    };
    if !page.services.is_empty() {
        // Preserve editor order and detect a missing monitor before committing.
        let ids: Vec<_> = page.services.iter().map(|s| s.monitor_id).collect();
        let names: Vec<_> = page.services.iter().map(|s| s.name.as_str()).collect();
        let groups: Vec<_> = page.services.iter().map(|s| s.group.as_str()).collect();
        let inserted = db
            .execute(
                "INSERT INTO status_page_services(page_id,monitor_id,name,group_name,position)
             SELECT $1,m.id,s.name,s.group_name,s.ordinality-1
             FROM unnest($2::bigint[], $3::text[], $4::text[]) WITH ORDINALITY
                  AS s(monitor_id,name,group_name,ordinality)
             JOIN monitors m ON m.id=s.monitor_id",
                &[&id, &ids, &names, &groups],
            )
            .await?;
        if inserted != ids.len() as u64 {
            return Err(invalid("选择的监控不存在，请刷新后重试"));
        }
    }
    detail(db, id).await
}

pub async fn delete(db: &Transaction<'_>, id: i64, revision: i64) -> Result<()> {
    if id == 1 {
        return Err(invalid("不能删除默认状态页"));
    }
    let changed = db
        .execute(
            "DELETE FROM status_pages WHERE id=$1 AND revision=$2",
            &[&id, &revision],
        )
        .await?;
    check_revision(db, id, changed).await
}

pub async fn published(db: &Transaction<'_>, slug: &str) -> Result<bool> {
    Ok(db
        .query_opt(
            "SELECT 1 FROM status_pages WHERE slug=$1 AND published",
            &[&slug],
        )
        .await?
        .is_some())
}

// Look up a single published page; never serialize the admin page or any IDs.
pub async fn public(db: &Transaction<'_>, slug: &str) -> Result<Value> {
    let at = now();
    let row = db
        .query_opt(
            "SELECT id,title,logo,announcements FROM status_pages WHERE slug=$1 AND published",
            &[&slug],
        )
        .await?
        .ok_or(MISSING_PAGE)?;
    let mut notices = announcements(row.try_get(3)?)?;
    notices.retain(|notice| notice.visible(at));
    let items = stats::summaries(db, at, None, Some(row.try_get(0)?)).await?;
    Ok(json!({
        "at": at,
        "title": row.try_get::<_, String>(1)?,
        "logo": row.try_get::<_, String>(2)?,
        "announcements": notices,
        "items": items,
    }))
}
