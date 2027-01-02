//! The database stores observations and the write journal. Provider calls
//! happen outside transactions and under a per-account guard, including polls.
use super::{
    records::{Edit, Mutation},
    vault::{KEY_ERROR, Key},
    *,
};
use crate::{
    Error, Result, Shared, internal, invalid,
    store::{
        dns::{self as db, Account, Detail, ZoneRow},
        now,
    },
};
use axum::http::StatusCode;
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore},
    time::{Instant, timeout},
};

pub(super) const STALE: Error = Error(
    StatusCode::CONFLICT,
    "DNS 配置或解析记录已变化，请刷新后重新核对",
);
const BUSY: Error = Error(StatusCode::SERVICE_UNAVAILABLE, "DNS 服务繁忙，请稍后再试");
const UNCERTAIN: &str = "无法确认写入结果，请重新读取并核对服务商记录，避免重复提交";
const DENIED: &str = "服务正在停止，未提交新的 DNS 变更";
const MAX_DETAILS: usize = 50;

impl From<DnsError> for Error {
    fn from(err: DnsError) -> Self {
        match err {
            DnsError::Invalid(reason) => invalid(reason),
            _ => Error(StatusCode::BAD_GATEWAY, err.message()),
        }
    }
}

pub(super) async fn remote<T>(op: impl Future<Output = DnsResult<T>>) -> DnsResult<T> {
    timeout(Duration::from_secs(90), op)
        .await
        .unwrap_or(Err(DnsError::Unknown("DNS 服务商请求超时，请重新读取核对")))
}

pub struct Service {
    pub(crate) registry_lookup: registration::Lookup,
    pub(super) registry_wake: Arc<tokio::sync::Notify>,
    key_path: PathBuf,
    pub(super) local: bool,
    locks: Mutex<HashMap<i64, Weak<AsyncMutex<()>>>>,
    slots: Arc<Semaphore>,
}

pub(super) struct Guard {
    _account: OwnedMutexGuard<()>,
    _slot: OwnedSemaphorePermit,
}

impl Service {
    pub fn new(dir: &Path, local: bool) -> Self {
        Self {
            registry_lookup: registration::dates,
            registry_wake: Arc::new(tokio::sync::Notify::new()),
            key_path: dir.join("dns.key"),
            local,
            locks: Mutex::default(),
            slots: Arc::new(Semaphore::new(8)),
        }
    }

    pub(super) async fn key(&self, create: bool) -> Result<Key> {
        let path = self.key_path.clone();
        tokio::task::spawn_blocking(move || Key::load(&path, create))
            .await
            .map_err(|_| KEY_ERROR)?
    }

    fn gate(&self, id: i64) -> Arc<AsyncMutex<()>> {
        // Preserve live gates so two operations cannot acquire different locks
        // for the same account, even after an interrupted registry update.
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        locks.retain(|_, v| v.strong_count() > 0);
        locks.get(&id).and_then(Weak::upgrade).unwrap_or_else(|| {
            let gate = Arc::new(AsyncMutex::new(()));
            locks.insert(id, Arc::downgrade(&gate));
            gate
        })
    }

    pub(super) async fn lock(&self, id: i64) -> Result<Guard> {
        let gate = self.gate(id);
        timeout(Duration::from_secs(10), async {
            let account = gate.lock_owned().await;
            let slot = self.slots.clone().acquire_owned().await.map_err(|_| BUSY)?;
            Ok(Guard {
                _account: account,
                _slot: slot,
            })
        })
        .await
        .map_err(|_| BUSY)?
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    #[serde(flatten)]
    listing: Listing,
    version: String,
    synced_at: i64,
    stale: bool,
    error: String,
}

/// The index in another browser tab may still describe a previous account
/// binding. Qualify both fresh and cached responses with the live identity.
#[derive(Serialize)]
pub struct RecordPage {
    account_id: i64,
    account_revision: i64,
    zone_name: String,
    capabilities: Spec,
    #[serde(flatten)]
    snapshot: Snapshot,
}

struct Session {
    _guard: Guard,
    account: Account,
    row: ZoneRow,
    zone: Zone,
    provider: &'static dyn Provider,
    client: Client,
    key: Key,
}

impl Session {
    async fn open(app: &Shared, id: i64) -> Result<Self> {
        let owner = app
            .db
            .read(async |tx| Ok(db::zone(tx, id).await?.account_id))
            .await?;
        let guard = app.dns.lock(owner).await?;
        let (row, account) = app
            .db
            .read(async |tx| {
                let row = db::zone(tx, id).await?;
                if row.account_id != owner {
                    return Err(STALE);
                }
                Ok((row, db::account(tx, owner).await?))
            })
            .await?;
        let provider = provider(&account.provider)?;
        let key = app.dns.key(false).await?;
        let client = Client::new(key.credentials(&account)?, app.dns.local);
        let zone = Zone {
            id: row.remote_id.clone(),
            name: row.name.clone(),
            count: row.count,
        };
        Ok(Self {
            _guard: guard,
            row,
            zone,
            account,
            provider,
            client,
            key,
        })
    }

    async fn fetch(&self) -> DnsResult<Snapshot> {
        let mut listing = remote(self.provider.records(&self.client, &self.zone)).await?;
        let spec = self.provider.capabilities(&listing);
        records::prepare(&spec, &mut listing)?;
        listing.min_ttl = Some(spec.min_ttl.max(listing.min_ttl.unwrap_or_default()));
        let version = records::version(
            self.account.id,
            self.account.revision,
            self.row.id,
            &self.zone.name,
            &listing,
        );
        Ok(Snapshot {
            listing,
            version,
            synced_at: now(),
            stale: false,
            error: String::new(),
        })
    }

    async fn cached(&self, app: &Shared) -> Result<Option<Snapshot>> {
        let bytes = app
            .db
            .read(async |tx| db::snapshot(tx, self.row.id).await)
            .await?;
        bytes
            .map(|blob| self.key.snapshot(&self.row, &blob))
            .transpose()
    }

    // A poll, a manual refresh and a preflight read advance the same baseline.
    // Never compare the result of our own mutation as an external change.
    async fn refresh(&self, app: &Shared, fallback: bool) -> Result<Snapshot> {
        let fresh = match self.fetch().await {
            Ok(s) => s,
            Err(err) => {
                if err == DnsError::Auth {
                    accounts::failure(app, &self.account, "verify", &self.zone.name, err).await?;
                }
                if fallback && let Some(mut cached) = self.cached(app).await? {
                    cached.stale = true;
                    cached.version.clear();
                    cached.error = err.message().into();
                    return Ok(cached);
                }
                return Err(err.into());
            }
        };
        let changes = if self.account.watch
            && self.row.watch_ready
            && let Some(old) = self.cached(app).await?
        {
            records::diff(
                fresh.listing.backend(&self.account.provider),
                &old.listing.records,
                &fresh.listing.records,
            )
        } else {
            Vec::new()
        };
        let bytes = self.key.seal_snapshot(&self.row, &fresh)?;
        let count = fresh.listing.records.len() as u32;
        app.db
            .run(async |tx| {
                if !changes.is_empty() {
                    let total = changes.len();
                    let id = db::start(
                        tx,
                        &self.account,
                        &self.zone.name,
                        "external",
                        &details(&changes),
                        total,
                    )
                    .await?;
                    db::finish(tx, id, "success", total, "").await?;
                }
                if self.account.error == DnsError::Auth.message() {
                    db::account_error(tx, self.account.id, "").await?;
                }
                db::store_snapshot(tx, self.row.id, &bytes, count, fresh.synced_at).await
            })
            .await?;
        Ok(fresh)
    }
}

pub async fn read(app: &Shared, id: i64) -> Result<RecordPage> {
    let session = Session::open(app, id).await?;
    let snapshot = session.refresh(app, true).await?;
    Ok(RecordPage {
        account_id: session.account.id,
        account_revision: session.account.revision,
        zone_name: session.zone.name,
        capabilities: session.provider.capabilities(&snapshot.listing),
        snapshot,
    })
}

fn details(edits: &[Edit]) -> Vec<Detail> {
    edits
        .iter()
        .take(MAX_DETAILS)
        .map(|edit| Detail {
            before: edit.before.as_ref().map(records::redacted),
            after: edit.after.as_ref().map(records::redacted),
        })
        .collect()
}

#[derive(Serialize)]
pub struct Report {
    id: i64,
    status: &'static str,
    completed: usize,
    total: usize,
    error: &'static str,
}

pub async fn change(app: &Shared, id: i64, mutation: Mutation) -> Result<Report> {
    if !(1..=MAX_DETAILS).contains(&mutation.changes.len()) || mutation.version.is_empty() {
        return Err(invalid("请携带当前解析版本，每次提交 1 至 50 项变更"));
    }
    let session = Session::open(app, id).await?;
    let current = session.refresh(app, false).await?;
    if current.version != mutation.version {
        return Err(STALE);
    }
    let edits = records::plan(
        &session.provider.capabilities(&current.listing),
        &session.zone,
        &current.listing,
        &mutation.changes,
    )?;
    let stop = app.runtime.stop.subscribe();
    if *stop.borrow() {
        return Err(Error(StatusCode::SERVICE_UNAVAILABLE, DENIED));
    }
    // From the first durable intent until finalization a browser disconnect
    // cannot release the account lock or abandon an in-flight write.
    let app = app.clone();
    tokio::spawn(async move {
        let _drain = stop;
        session.execute(&app, current, edits).await
    })
    .await
    .map_err(|_| internal(UNCERTAIN))?
}

impl Session {
    async fn execute(
        &self,
        app: &Shared,
        mut current: Snapshot,
        edits: Vec<Edit>,
    ) -> Result<Report> {
        let action = if edits.len() > 1 {
            "batch"
        } else {
            match edits[0].change() {
                Change::Create(_) => "create",
                Change::Delete(_) => "delete",
                Change::Update { .. } => "update",
            }
        };
        let total = edits.len();
        let items = details(&edits);
        let id = app
            .db
            .run(async |tx| {
                db::start(tx, &self.account, &self.zone.name, action, &items, total).await
            })
            .await?;
        let mut report = Report {
            id,
            status: "success",
            completed: 0,
            total,
            error: "",
        };
        let started = Instant::now();
        for edit in &edits {
            let result = if *app.runtime.stop.borrow() {
                Err(DnsError::Rejected(DENIED))
            } else if started.elapsed() > Duration::from_secs(240) {
                Err(DnsError::Rejected("批量处理超时，已停止后续变更"))
            } else {
                self.apply(&mut current, edit).await
            };
            if let Err(err) = result {
                report.status = if report.completed > 0 {
                    "partial"
                } else if matches!(err, DnsError::Unknown(_)) {
                    "unknown"
                } else {
                    "failed"
                };
                report.error = err.message();
                break;
            }
            report.completed += 1;
            if report.completed < total {
                // Checkpoint each confirmed step. A later crash must not hide
                // completed work or cause a poll to report it a second time.
                self.checkpoint(app, &current, &report, false).await?;
            }
        }
        self.checkpoint(app, &current, &report, true).await?;
        Ok(report)
    }

    async fn checkpoint(
        &self,
        app: &Shared,
        current: &Snapshot,
        report: &Report,
        done: bool,
    ) -> Result<()> {
        if self
            .save_progress(app, current, report, done)
            .await
            .is_err()
        {
            // A snapshot or commit may have failed after a successful write.
            // Stop immediately. Retry only finalization, never the DNS call.
            if app
                .db
                .run(async |tx| db::interrupt(tx, report.id, report.completed).await)
                .await
                .is_err()
            {
                eprintln!(
                    "无法保存 DNS 变更 {} 的结果，将在数据库恢复后重新核对",
                    report.id
                );
            }
            return Err(internal(UNCERTAIN));
        }
        Ok(())
    }

    async fn save_progress(
        &self,
        app: &Shared,
        current: &Snapshot,
        report: &Report,
        done: bool,
    ) -> Result<()> {
        let bytes = self.key.seal_snapshot(&self.row, current)?;
        let count = current.listing.records.len() as u32;
        app.db
            .run(async |tx| {
                db::store_snapshot(tx, self.row.id, &bytes, count, current.synced_at).await?;
                if done {
                    if report.error == DnsError::Auth.message() {
                        db::account_error(tx, self.account.id, report.error).await?;
                    }
                    db::finish(tx, report.id, report.status, report.completed, report.error).await
                } else {
                    db::progress(tx, report.id, report.completed).await
                }
            })
            .await
    }

    // A write is attempted once. Only read requests may be repeated while
    // waiting for a provider's control plane to reflect the mutation.
    async fn apply(&self, current: &mut Snapshot, edit: &Edit) -> DnsResult<()> {
        let live =
            records::for_live(edit, &current.listing).map_err(|e| DnsError::Rejected(e.1))?;
        let reply = remote(
            self.provider
                .apply(&self.client, &self.zone, &current.listing, live),
        )
        .await;
        if let Err(err) = reply
            && !matches!(err, DnsError::Unknown(_))
        {
            return Err(err);
        }
        let provider = current.listing.backend(&self.account.provider);
        for delay in [0, 250, 750] {
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            match self.fetch().await {
                Ok(next) if records::confirmed(provider, &current.listing, &next.listing, edit) => {
                    *current = next;
                    return Ok(());
                }
                Ok(_) => (),
                Err(_) => break,
            }
        }
        // Keep the last confirmed baseline. Another operator may have made
        // concurrent changes that must still be picked up by the next poll.
        Err(reply.err().unwrap_or(DnsError::Unknown(UNCERTAIN)))
    }
}

async fn poll(app: &Shared, id: i64) -> Result<()> {
    let session = Session::open(app, id).await?;
    if session.account.watch {
        session.refresh(app, false).await?;
    }
    Ok(())
}

pub fn start_watch(app: &Shared) {
    let weak = Arc::downgrade(app);
    let mut stop = app.runtime.stop.subscribe();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await;
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                _ = tick.tick() => (),
            }
            let Some(app) = weak.upgrade() else { break };
            let Ok(ids) = app
                .db
                .run(async |tx| {
                    // An in-flight attempt owns its gate from before the journal
                    // insert through COMMIT. Never wait for that gate inside SQL.
                    for (change, account) in db::pending(tx).await? {
                        if let Ok(_guard) = app.dns.gate(account).try_lock_owned() {
                            db::interrupt(tx, change, 0).await?;
                        }
                    }
                    db::due(tx, 16).await
                })
                .await
            else {
                eprintln!("无法读取 DNS 检查计划");
                continue;
            };
            let work = stream::iter(ids).for_each_concurrent(3, |id| {
                let app = &app;
                async move {
                    if poll(app, id).await.is_err() {
                        eprintln!("DNS 域名 {id} 检查失败");
                    }
                }
            });
            tokio::select! {
                _ = stop.changed() => break,
                _ = work => (),
            }
        }
    });
}
