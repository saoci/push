use super::*;

// public_name controls only the membership on /status. Preserve group and order.
pub(super) async fn set_default(db: &Transaction<'_>, id: i64, name: &str) -> Result<()> {
    let changed = if name.is_empty() {
        db.execute(
            "DELETE FROM status_page_services WHERE page_id=1 AND monitor_id=$1",
            &[&id],
        )
        .await?
    } else {
        db.execute(
            "INSERT INTO status_page_services AS s(page_id,monitor_id,name,position)
             VALUES(1,$1,$2,(SELECT coalesce(max(position),0)+1 FROM status_page_services WHERE page_id=1))
             ON CONFLICT(page_id,monitor_id) DO UPDATE SET name=excluded.name WHERE s.name<>excluded.name",
            &[&id,&name],
        ).await?
    };
    if changed > 0 {
        db.execute(
            "UPDATE status_pages SET revision=revision+1 WHERE id=1",
            &[],
        )
        .await?;
    }
    Ok(())
}

impl Monitor {
    // The probe lease revision changes on every check. Only fields editable
    // through the monitor form (including its default-page alias) matter here.
    pub(super) fn config_revision(&self, alias: &str) -> Result<String> {
        Ok(auth::digest(&encode(&(self.id, &self.config, alias))?))
    }
}

pub(super) async fn edit_revision(db: &Transaction<'_>, monitor: &Monitor) -> Result<String> {
    let row = db
        .query_opt(
            "SELECT name FROM status_page_services WHERE page_id=1 AND monitor_id=$1",
            &[&monitor.id],
        )
        .await?;
    let alias = row
        .as_ref()
        .map(|r| r.try_get("name"))
        .transpose()?
        .unwrap_or_default();
    monitor.config_revision(alias)
}
