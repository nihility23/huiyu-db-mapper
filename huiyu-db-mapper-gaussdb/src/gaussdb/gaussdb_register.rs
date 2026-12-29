use super::gaussdb_manager::{GaussDbConnectionManager, GaussDbPool};
use deadpool::Runtime;
use huiyu_db_mapper_core::base::config::DbConfig;
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::pool::db_manager::{DbManager, DbRegister};
use std::time::Duration;

pub const GAUSSDB_DB_REGISTER: GaussDbDbRegister = GaussDbDbRegister;
pub struct GaussDbDbRegister;

impl DbRegister for GaussDbDbRegister {
    fn register_db(&self, config: &DbConfig) -> Result<(), DatabaseError> {
        Self::check_config(self, config)?;
        DbManager::<GaussDbPool>::register(config, |config| {
            let url = config.url.as_ref().ok_or_else(|| {
                DatabaseError::ConfigNotFoundError("Database url is missing".to_string())
            })?;
            let mut manager = GaussDbConnectionManager::new(url, config.timeout)?;
            // URL 中未携带账号/密码时，回退使用 DbConfig 中的独立字段
            if let Some(username) = &config.username {
                if manager.config_ref().get_user().is_none() {
                    manager.config_mut().user(username.clone());
                }
            }
            if let Some(password) = &config.password {
                if manager.config_ref().get_password().is_none() {
                    manager.config_mut().password(password.clone());
                }
            }
            GaussDbPool::builder(manager)
                .runtime(Runtime::Tokio1)
                .max_size(config.max_size.unwrap_or(16) as usize)
                .wait_timeout(Some(
                    Duration::from_secs(config.timeout.unwrap_or(3) as u64),
                ))
                .build()
                .map_err(|e| DatabaseError::PoolCreateError(e.to_string()))
        })?;
        Ok(())
    }
}
