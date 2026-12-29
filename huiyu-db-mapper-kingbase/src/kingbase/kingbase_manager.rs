use deadpool::managed::{Manager, Metrics, Object, Pool, RecycleError, RecycleResult};
use huiyu_db_mapper_core::base::error::DatabaseError;
use std::time::Duration;
use tokio_kingbase::{Client, Config, NoTls};

/// 基于 `tokio-kingbase`（rust-kingbase 原生异步驱动）的 deadpool 连接管理器。
///
/// `tokio-kingbase::connect` 返回的 `Connection` 负责底层网络收发，
/// 需交给独立 Tokio 任务运行；`Client` 则是可复用的客户端句柄。
#[derive(Clone)]
pub struct KingbaseConnectionManager {
    config: Config,
}

impl KingbaseConnectionManager {
    /// 从连接串构造连接管理器。
    ///
    /// 连接串支持 `kingbase://user:pwd@host:54321/dbname?sslmode=disable`
    /// 或 `host=... port=54321 user=... password=... dbname=...` 键值对形式；
    /// 省略端口时驱动默认使用 `54321`。
    pub fn new(url: &str, timeout: Option<u16>) -> Result<Self, DatabaseError> {
        let mut config: Config = url.parse().map_err(|e| {
            DatabaseError::ConfigNotFoundError(format!("Invalid kingbase connection url: {}", e))
        })?;
        if let Some(timeout) = timeout {
            config.connect_timeout(Duration::from_secs(timeout as u64));
        }
        config.keepalives(true);
        Ok(Self { config })
    }

    /// 使用已解析的 `tokio_kingbase::Config` 构造连接管理器，便于按需设置 TLS / 认证选项。
    pub fn from_config(config: Config) -> Self {
        Self { config }
    }

    /// 返回驱动配置的只读引用。
    pub fn config_ref(&self) -> &Config {
        &self.config
    }

    /// 返回驱动配置的可变引用，供调用方补充认证/TLS 参数。
    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }
}

pub type KingbasePool = Pool<KingbaseConnectionManager>;
pub type KingbaseObject = Object<KingbaseConnectionManager>;

impl Manager for KingbaseConnectionManager {
    type Type = Client;
    type Error = tokio_kingbase::Error;

    async fn create(&self) -> Result<Self::Type, Self::Error> {
        let (client, connection) = self.config.connect(NoTls).await?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::error!("kingbase connection task exited with error: {:?}", e);
            }
        });
        Ok(client)
    }

    async fn recycle(&self, client: &mut Self::Type, _: &Metrics) -> RecycleResult<Self::Error> {
        if client.is_closed() {
            return Err(RecycleError::message("kingbase connection is closed"));
        }
        client.simple_query("SELECT 1").await?;
        Ok(())
    }
}
