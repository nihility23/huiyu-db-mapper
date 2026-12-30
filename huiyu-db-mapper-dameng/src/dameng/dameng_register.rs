use super::dameng_manager::{DamengConnectionManager, DamengPool};
use deadpool::Runtime;
use huiyu_db_mapper_core::base::config::DbConfig;
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::pool::db_manager::{DbManager, DbRegister};
use std::time::Duration;

pub const DAMENG_DB_REGISTER: DamengDbRegister = DamengDbRegister;
pub struct DamengDbRegister;

impl DbRegister for DamengDbRegister {
    fn register_db(&self, config: &DbConfig) -> Result<(), DatabaseError> {
        Self::check_config(self, config)?;
        DbManager::<DamengPool>::register(config, |config| {
            let url = config.url.as_ref().ok_or_else(|| {
                DatabaseError::ConfigNotFoundError("Database url is missing".to_string())
            })?;
            let mut manager = DamengConnectionManager::new(url, config.timeout)?;
            // URL 中未携带账号/密码时，回退使用 DbConfig 中的独立字段
            if let Some(username) = &config.username {
                if manager.options_ref().user.is_empty() {
                    manager.options_mut().user = username.clone();
                }
            }
            if let Some(password) = &config.password {
                if manager.options_ref().password.is_empty() {
                    manager.options_mut().password = password.clone();
                }
            }
            DamengPool::builder(manager)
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
