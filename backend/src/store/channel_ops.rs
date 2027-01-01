use super::*;
use channels::save_channel;
use std::collections::HashSet;
use subtle::ConstantTimeEq;

impl Db {
    pub async fn copy_channel(
        &self,
        id: i64,
        name: String,
        local: bool,
    ) -> Result<(Channel, Option<String>)> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let source = by_id(&tx, id)?;
            if source.kind == "inbox" {
                return Err(invalid("不能复制内置通道"));
            }
            // Never create an ambiguous WebSocket destination with a shared key.
            let key = (source.kind == "websocket")
                .then(crate::auth::random_key)
                .transpose()?;
            let edit = Edit {
                name,
                kind: source.kind,
                enabled: false,
                secret: key.clone().unwrap_or(source.secret),
                target: source.target,
                signing_key: Some(source.signing_key),
                note: Some(source.note),
                config: Some(source.config),
                members: Some(source.members),
                ..Default::default()
            };
            let copy = save_channel(&tx, None, edit, local)?;
            tx.commit()?;
            Ok((copy, key))
        })
        .await
    }

    pub async fn set_channels_enabled(
        &self,
        ids: Vec<i64>,
        enabled: bool,
        local: bool,
    ) -> Result<Vec<i64>> {
        let mut seen = HashSet::new();
        if ids.is_empty() || ids.iter().any(|&id| id <= 0 || !seen.insert(id)) {
            return Err(invalid("请选择通道，不可重复或使用无效编号"));
        }
        self.run(move |db| {
            let tx = db.transaction()?;
            let mut changed = Vec::new();
            for id in ids {
                let ch = by_id(&tx, id)?;
                if ch.kind == "inbox" {
                    return Err(invalid("不能修改内置通道"));
                }
                // No-op selections must not change the retry guard.
                if ch.enabled == enabled {
                    continue;
                }
                let edit = Edit {
                    name: ch.name,
                    kind: ch.kind,
                    enabled,
                    ..Default::default()
                };
                save_channel(&tx, Some(id), edit, local)?;
                changed.push(id);
            }
            tx.commit()?;
            Ok(changed)
        })
        .await
    }

    // Run the final attach in the same serialized worker as edits so a
    // stale HTTP upgrade cannot displace a newer authenticated client.
    pub async fn with_websocket<T: Send + 'static>(
        &self,
        name: Option<String>,
        digest: String,
        accept: impl FnOnce(i64) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.run(move |db| {
            let mut stmt = db.prepare_cached(
                "SELECT id,secret FROM channels WHERE kind='websocket' AND enabled=1
                 AND (?1 IS NULL OR name=?1)",
            )?;
            let mut rows = stmt.query([name])?;
            let mut selected = None;
            while let Some(row) = rows.next()? {
                let key = crate::auth::digest(&row.get::<_, String>(1)?);
                if bool::from(key.as_bytes().ct_eq(digest.as_bytes())) {
                    if selected.is_some() {
                        return Err(crate::auth::DENIED);
                    }
                    selected = Some(row.get(0)?);
                }
            }
            accept(selected.ok_or(crate::auth::DENIED)?)
        })
        .await
    }

    pub async fn websocket_ids(&self) -> Result<Vec<i64>> {
        self.run(|db| {
            let mut stmt =
                db.prepare("SELECT id FROM channels WHERE kind='websocket' ORDER BY id")?;
            Ok(stmt
                .query_map([], |r| r.get(0))?
                .collect::<sql::Result<Vec<_>>>()?)
        })
        .await
    }
}
