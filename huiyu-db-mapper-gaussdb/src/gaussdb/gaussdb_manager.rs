use deadpool::managed::{Manager, Metrics, Object, Pool, RecycleError, RecycleResult};
use huiyu_db_mapper_core::base::error::DatabaseError;
use std::time::Duration;
use tokio_gaussdb::{Client, Config, NoTls};

/// 基于 `tokio-gaussdb`（gaussdb-rust 原生异步驱动）的 deadpool 连接管理器。
///
/// `tokio-gaussdb::Config::connect` 返回的 `Connection` 负责底层网络收发，
/// 需交给独立 Tokio 任务运行；`Client` 则是可复用的客户端句柄。
#[derive(Clone)]
pub struct GaussDbConnectionManager {
    config: Config,
}

impl GaussDbConnectionManager {
    /// 从连接串构造连接管理器。
    ///
    /// 连接串支持 `gaussdb://user:pwd@host:5433/dbname?sslmode=disable`、
    /// `postgresql://...` 或 `host=... port=5433 user=... password=... dbname=...` 键值对形式。
    /// 由于 `tokio-gaussdb` 仅识别 `postgres://` / `postgresql://` 前缀，
    /// 此处会将 `gaussdb://` / `opengauss://` 归一化为 `postgresql://`。
    /// 省略端口时驱动默认使用 `5432`（GaussDB / openGauss 常见端口为 `5433`，建议显式指定）。
    pub fn new(url: &str, timeout: Option<u16>) -> Result<Self, DatabaseError> {
        let normalized = if let Some(rest) = url.strip_prefix("gaussdb://") {
            format!("postgresql://{}", rest)
        } else if let Some(rest) = url.strip_prefix("opengauss://") {
            format!("postgresql://{}", rest)
        } else {
            url.to_string()
        };
        let mut config: Config = normalized.parse().map_err(|e| {
            DatabaseError::ConfigNotFoundError(format!("Invalid gaussdb connection url: {}", e))
        })?;
        if let Some(timeout) = timeout {
            config.connect_timeout(Duration::from_secs(timeout as u64));
        }
        config.keepalives(true);
        Ok(Self { config })
    }

    /// 使用已解析的 `tokio_gaussdb::Config` 构造连接管理器，便于按需设置 TLS / 认证选项。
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

pub type GaussDbPool = Pool<GaussDbConnectionManager>;
pub type GaussDbObject = Object<GaussDbConnectionManager>;

impl Manager for GaussDbConnectionManager {
    type Type = Client;
    type Error = tokio_gaussdb::Error;

    async fn create(&self) -> Result<Self::Type, Self::Error> {
        let (client, connection) = self.config.connect(NoTls).await?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::error!("gaussdb connection task exited with error: {:?}", e);
            }
        });
        Ok(client)
    }

    async fn recycle(&self, client: &mut Self::Type, _: &Metrics) -> RecycleResult<Self::Error> {
        if client.is_closed() {
            return Err(RecycleError::message("gaussdb connection is closed"));
        }
        client.simple_query("SELECT 1").await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gaussdb_url_scheme() {
        let manager = GaussDbConnectionManager::new(
            "gaussdb://gaussdb:Gaussdb%40123@localhost:5433/postgres?sslmode=disable",
            Some(5),
        )
        .unwrap();
        assert_eq!(manager.config_ref().get_user(), Some("gaussdb"));
        assert_eq!(manager.config_ref().get_dbname(), Some("postgres"));
        assert_eq!(manager.config_ref().get_ports(), &[5433]);
        assert_eq!(
            manager.config_ref().get_connect_timeout(),
            Some(&Duration::from_secs(5))
        );
    }

    #[test]
    fn parses_key_value_connection_string() {
        let manager = GaussDbConnectionManager::new(
            "host=127.0.0.1 port=5433 user=gaussdb password=Gaussdb@123 dbname=postgres",
            None,
        )
        .unwrap();
        assert_eq!(manager.config_ref().get_user(), Some("gaussdb"));
        assert_eq!(manager.config_ref().get_ports(), &[5433]);
    }
}
