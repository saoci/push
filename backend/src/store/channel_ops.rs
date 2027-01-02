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
        self.run(async move |tx| {
            let source = by_id(tx, id).await?;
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
            let copy = save_channel(tx, None, edit, local).await?;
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
        self.run(async move |tx| {
            // Fetch and validate the entire selection before changing any revision.
            let rows = tx
                .query(
                    "SELECT c.* FROM unnest($1::bigint[]) WITH ORDINALITY AS s(id, pos)
                 JOIN channels c ON c.id=s.id ORDER BY s.pos",
                    &[&ids],
                )
                .await?;
            if rows.len() != ids.len() {
                return Err(MISSING);
            }
            let mut selection = channels::load_groups(tx, rows).await?;
            if selection.iter().any(|ch| ch.kind == "inbox") {
                return Err(invalid("不能修改内置通道"));
            }
            // A no-op must not invalidate the retry guard.
            selection.retain(|ch| ch.enabled != enabled);
            let changed = selection.iter().map(|ch| ch.id).collect::<Vec<_>>();
            if changed.is_empty() {
                return Ok(changed);
            }
            channels::check_editable(tx, &changed, enabled).await?;
            channels::validate_members(tx, &selection).await?;
            for ch in &mut selection {
                ch.enabled = enabled;
                crate::delivery::validate(ch, local)?;
            }
            tx.execute(
                "UPDATE channels SET enabled=$1,revision=revision+1 WHERE id=ANY($2)",
                &[&enabled, &changed],
            )
            .await?;
            Ok(changed)
        })
        .await
    }

    // Run the final attach under the same transaction lock as edits so a
    // stale HTTP upgrade cannot displace a newer authenticated client.
    pub async fn with_websocket<T: Send + 'static>(
        &self,
        name: Option<String>,
        digest: String,
        accept: impl FnOnce(i64) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.run(async move |db| {
            let rows = db
                .query(
                    "SELECT id,secret FROM channels WHERE kind='websocket' AND enabled
                 AND ($1::text IS NULL OR name=$1)",
                    &[&name],
                )
                .await?;
            let mut selected = None;
            for row in rows {
                let key = crate::auth::digest(row.try_get(1)?);
                if bool::from(key.as_bytes().ct_eq(digest.as_bytes())) {
                    if selected.is_some() {
                        return Err(crate::auth::DENIED);
                    }
                    selected = Some(row.try_get(0)?);
                }
            }
            accept(selected.ok_or(crate::auth::DENIED)?)
        })
        .await
    }

    pub async fn websocket_ids(&self) -> Result<Vec<i64>> {
        self.read(async |db| {
            db.query(
                "SELECT id FROM channels WHERE kind='websocket' ORDER BY id",
                &[],
            )
            .await?
            .iter()
            .map(|row| Ok(row.try_get(0)?))
            .collect()
        })
        .await
    }
}
