use super::*;
use deadpool_postgres::{Manager, Pool, Runtime};
use std::{sync::Arc, time::Duration};
use tokio_postgres::{Config, IsolationLevel};
use tokio_postgres_rustls::MakeRustlsConnect;

#[derive(Clone)]
pub struct Db {
    pool: Pool,
    writer: Arc<tokio::sync::Mutex<()>>,
    instance: String,
    pub(super) limits: Arc<crate::runtime::Limiter<(String, bool)>>,
    #[cfg(test)]
    schema: Arc<test_db::Schema>,
}

fn connection_config(url: &str) -> Result<Config> {
    if !url.starts_with("postgresql://") && !url.starts_with("postgres://") {
        return Err(invalid("DATABASE_URL 必须是 PostgreSQL 连接地址"));
    }
    let mut config = url
        .parse::<Config>()
        .map_err(|_| invalid("DATABASE_URL 格式或连接参数无效"))?;
    if config.get_connect_timeout().is_none() {
        config.connect_timeout(Duration::from_secs(10));
    }
    Ok(config)
}

fn pool(config: Config) -> Result<Pool> {
    let manager = Manager::new(config, MakeRustlsConnect::with_webpki_roots());
    Pool::builder(manager)
        .max_size(if cfg!(test) { 3 } else { 8 })
        .runtime(Runtime::Tokio1)
        .wait_timeout(Some(Duration::from_secs(15)))
        .create_timeout(Some(Duration::from_secs(15)))
        .build()
        .map_err(|_| internal("无法创建 PostgreSQL 连接池"))
}

impl Db {
    pub async fn open(url: &str) -> Result<Self> {
        let config = connection_config(url)?;
        #[cfg(test)]
        let schema = Arc::new(test_db::Schema::create(&config).await?);
        let db = Self {
            pool: pool(config)?,
            writer: Default::default(),
            instance: uuid::Uuid::new_v4().to_string(),
            limits: Default::default(),
            #[cfg(test)]
            schema,
        };
        db.initialize().await?;
        Ok(db)
    }

    async fn initialize(&self) -> Result<()> {
        let mut conn = self.connection().await?;
        let tx = self.begin_write(&mut conn).await?;
        tx.batch_execute(include_str!("../schema.sql")).await?;
        // Use a row, not a session lock: the connection may be transaction-pooled.
        let acquired = tx
            .execute(
                "INSERT INTO gateway_instance(id,owner) VALUES(1,$1)
                 ON CONFLICT(id) DO UPDATE SET owner=$1,renewed_at=clock_timestamp()
                 WHERE gateway_instance.renewed_at < clock_timestamp() - interval '30 seconds'",
                &[&self.instance],
            )
            .await?;
        if acquired == 0 {
            return Err(internal(
                "此数据库已有 Gateway 实例运行，异常退出后请等待 30 秒再启动",
            ));
        }
        // Only unclaimed jobs are safe to resume after restarting.
        tx.batch_execute(
            "UPDATE monitors SET busy_until=0 WHERE busy_until<>0;
             UPDATE monitor_alerts SET status='unknown' WHERE status='sending';
             UPDATE dns_changes SET status='unknown',error='服务重启，DNS 变更结果未知，请核对服务商记录'
               WHERE status='pending';
             UPDATE dns_notifications SET status='pending' WHERE status='waiting';
             UPDATE dns_notifications SET status='unknown',error='服务重启，通知投递结果未知'
               WHERE status='sending';
             UPDATE messages SET status='failed',failure_kind='unknown',
               completed_at=floor(extract(epoch FROM now()))::bigint,error='服务重启，投递结果未知'
             WHERE status='pending' AND NOT queued;",
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn release(&self) -> Result<()> {
        let mut conn = self.connection().await?;
        let tx = self.begin_write(&mut conn).await?;
        tx.execute(
            "DELETE FROM gateway_instance WHERE owner=$1",
            &[&self.instance],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn begin_write<'a>(
        &self,
        conn: &'a mut tokio_postgres::Client,
    ) -> Result<Transaction<'a>> {
        let tx = conn
            .build_transaction()
            .isolation_level(IsolationLevel::ReadCommitted)
            .start()
            .await?;
        #[cfg(test)]
        self.schema.select(&tx).await?;
        // Serialize startup DDL, recovery and writes in the same order. The
        // next statement must see the last commit even if it waited here.
        tx.batch_execute(
            "SET LOCAL lock_timeout = '10s'; SET LOCAL statement_timeout = '60s';
             SELECT pg_advisory_xact_lock(hashtextextended(current_schema(), 31415926))",
        )
        .await?;
        Ok(tx)
    }

    async fn renewal_due(&self, tx: &Transaction<'_>) -> Result<bool> {
        Ok(tx
            .query_opt(
                "SELECT renewed_at < clock_timestamp() - interval '10 seconds'
                 FROM gateway_instance WHERE id=1 AND owner=$1",
                &[&self.instance],
            )
            .await?
            .ok_or(Error(
                StatusCode::SERVICE_UNAVAILABLE,
                "此数据库已由其他 Gateway 实例接管",
            ))?
            .try_get(0)?)
    }

    pub async fn check_health(&self) -> Result<()> {
        self.read(async |tx| self.renewal_due(tx).await.map(|_| ()))
            .await
    }

    pub async fn run<T>(&self, f: impl AsyncFnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        self.write(true, f).await
    }

    pub(super) async fn write<T>(
        &self,
        commit: bool,
        f: impl AsyncFnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        // Serialize multi-table decisions before borrowing a connection so a
        // burst of queued writes cannot exhaust the pool used by readers.
        let _writer = self.writer.lock().await;
        let mut conn = self.connection().await?;
        let tx = self.begin_write(&mut conn).await?;
        // The scheduler writes even while idle. Renew at most once per 10s
        // and fence stale workers if another instance has recovered the queue.
        if self.renewal_due(&tx).await? {
            tx.execute(
                "UPDATE gateway_instance SET renewed_at=clock_timestamp() WHERE id=1",
                &[],
            )
            .await?;
        }
        let result = f(&tx).await;
        if commit && result.is_ok() {
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        result
    }

    pub async fn read<T>(&self, f: impl AsyncFnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut conn = self.connection().await?;
        let tx = conn
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        #[cfg(test)]
        self.schema.select(&tx).await?;
        let value = f(&tx).await?;
        tx.commit().await?;
        Ok(value)
    }

    async fn connection(&self) -> Result<deadpool_postgres::Client> {
        #[cfg(not(test))]
        let connection = self.pool.get().await;
        #[cfg(test)]
        let connection = {
            let pool = self.pool.clone();
            test_db::runtime()
                .spawn(async move { pool.get().await })
                .await
                .unwrap()
        };
        connection.map_err(|err| {
            eprintln!("PostgreSQL connection: {err}");
            internal("无法连接 PostgreSQL，请检查 DATABASE_URL 和网络")
        })
    }
}

#[cfg(test)]
mod test_db {
    use super::*;

    // A worker may still hold a transaction when its per-test runtime shuts
    // down. Keep the socket drivers alive until rollback and cleanup finish.
    pub(super) fn runtime() -> &'static tokio::runtime::Runtime {
        static IO: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
        IO.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap()
        })
    }

    pub(super) struct Schema {
        name: String,
        config: Config,
    }

    impl Schema {
        pub async fn create(config: &Config) -> Result<Self> {
            let name = format!("gateway_test_{}", uuid::Uuid::new_v4().simple());
            let client = pool(config.clone())?.get().await.map_err(|err| {
                eprintln!("PostgreSQL test connection: {err}");
                internal("无法连接测试数据库")
            })?;
            client
                .batch_execute(&format!("CREATE SCHEMA {name}"))
                .await?;
            Ok(Self {
                name,
                config: config.clone(),
            })
        }

        pub async fn select(&self, tx: &Transaction<'_>) -> Result<()> {
            // SET LOCAL works with external transaction poolers, too.
            tx.batch_execute(&format!(
                "SET LOCAL search_path TO {}; SET LOCAL idle_in_transaction_session_timeout = '5s'",
                self.name
            ))
            .await?;
            Ok(())
        }
    }

    impl Drop for Schema {
        fn drop(&mut self) {
            let name = self.name.clone();
            let config = self.config.clone();
            let (done, wait) = std::sync::mpsc::channel();
            runtime().spawn(async move {
                let pool = pool(config).unwrap();
                let client = pool.get().await.unwrap();
                client
                    .batch_execute(&format!("DROP SCHEMA {name} CASCADE"))
                    .await
                    .unwrap();
                let _ = done.send(());
            });
            if wait.recv_timeout(Duration::from_secs(40)).is_err() && !std::thread::panicking() {
                panic!("PostgreSQL test schema cleanup failed: {}", self.name);
            }
        }
    }

    impl Db {
        pub(crate) async fn test() -> Self {
            let url = std::env::var("TEST_DATABASE_URL")
                .or_else(|_| crate::database_url())
                .expect("请在测试环境配置 PostgreSQL 连接地址");
            Self::open(&url).await.unwrap()
        }

        fn new_instance(&self) -> Self {
            Self {
                pool: pool(self.schema.config.clone()).unwrap(),
                writer: Default::default(),
                instance: uuid::Uuid::new_v4().to_string(),
                limits: Default::default(),
                schema: self.schema.clone(),
            }
        }

        pub(crate) async fn reopen(&self) -> Self {
            self.release().await.unwrap();
            let db = self.new_instance();
            db.initialize().await.unwrap();
            db
        }
    }

    #[tokio::test]
    async fn only_a_new_owner_may_recover_interrupted_deliveries() {
        let active = Db::test().await;
        active
            .run(async |tx| {
                tx.batch_execute(
                    "INSERT INTO messages(channel_id,channel,kind,title,content)
                 VALUES(1,'inbox','inbox','','in flight')",
                )
                .await?;
                Ok(())
            })
            .await
            .unwrap();
        let second = active.new_instance();
        assert!(second.initialize().await.is_err());
        assert_eq!(
            active.history(Filter::default()).await.unwrap().items[0].status,
            "pending"
        );
        active
            .run(async |tx| {
                tx.batch_execute(
                    "UPDATE gateway_instance SET renewed_at=clock_timestamp()-interval '31 seconds'",
                )
                .await?;
                Ok(())
            })
            .await
            .unwrap();
        second.initialize().await.unwrap();
        assert_eq!(
            second.history(Filter::default()).await.unwrap().items[0].status,
            "failed"
        );
        assert!(active.claim().await.is_err());
        assert_eq!(
            active.check_health().await.unwrap_err().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        active.release().await.unwrap();
        second.check_health().await.unwrap();
        assert!(second.claim().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn pending_writers_leave_connections_for_readers() {
        let db = Db::test().await;
        let guard = db.writer.lock().await;
        let mut pending = Vec::new();
        for _ in 0..4 {
            let mut writer = Box::pin(db.claim());
            assert!(futures_util::poll!(&mut writer).is_pending());
            pending.push(writer);
        }
        assert_eq!(db.channels().await.unwrap().len(), 1);
        drop(guard);
        for writer in pending {
            assert!(writer.await.unwrap().is_none());
        }
    }
}
