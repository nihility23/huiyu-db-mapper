use futures_util::future::TryFutureExt;
use chrono::{Datelike, Timelike};
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::base::param::ParamValue;
use huiyu_db_mapper_core::pool::datasource::get_datasource_name;
use huiyu_db_mapper_core::pool::db_manager::DbManager;
use huiyu_db_mapper_core::sql::executor::{Executor, RowType};
use huiyu_db_mapper_core::util::time_util;
use tracing::info;
use tokio::sync::Mutex;
use std::sync::Arc;
use mysql_async::{Conn, FromRowError, Params, Pool, Row, Value};
use mysql_async::prelude::Queryable;
use tokio::task_local;
use huiyu_db_mapper_core::with_conn_scope;

task_local! {
    pub static MYSQL_CONN_REGISTER : Arc<Mutex<Conn>>;
}
#[derive(Clone)]
pub struct MysqlSqlExecutor;
// 全局单例
pub const MYSQL_SQL_EXECUTOR: MysqlSqlExecutor = MysqlSqlExecutor;

pub struct MysqlRow{
    row: Row
}

impl RowType for MysqlRow {
    fn col_to_v_by_index(&self, col_index: usize) -> Result<ParamValue, DatabaseError>
    where
        Self: Sized
    {
        let v = self.row.get(col_index);
        if v.is_none(){
            return Ok(ParamValue::Null);
        }
        Ok(value_to_param_value(v.unwrap())?)
    }

    fn col_to_v_by_name(&self, col_name: &str) -> Result<ParamValue, DatabaseError>
    where
        Self: Sized
    {
        let v = self.row.get(col_name);
        if v.is_none(){
            return Ok(ParamValue::Null);
        }
        Ok(value_to_param_value(v.unwrap())?)
    }
}

impl Executor for MysqlSqlExecutor {

    type Row<'a> = MysqlRow;
    type Conn = Conn;

    async fn query<T, R, F, Q>(&self, conn: Arc<Mutex<Self::Conn>>, sql: &str, params: &Vec<ParamValue>, mapper: F, processor: Q) -> Result<R, DatabaseError>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: for<'a> Fn(&Self::Row<'a>) -> Result<T, DatabaseError> + Send + 'static + Sync,
        Q: FnOnce(Vec<T>) -> Result<R, DatabaseError> + Send + 'static
    {
        let sql = sql.to_string();
        let params = params.clone();
        let mut conn = conn.lock().await;
        let stat = conn.prep(sql).map_err(|e| DatabaseError::ExecuteError(e.to_string())).await?;
        let mut vec = Vec::new();
        for param in params.iter() {
            vec.push(param_value_to_value(param)?);
        }
        let res = conn.exec_map(stat, Params::Positional(vec),|row: Row|{
            let res = mapper(&MysqlRow{row: row.clone()}).map_err(|_| FromRowError(row));
            res
        }).map_err(|e| DatabaseError::RowConvertError(e.to_string())).await?;
        let mut vec = Vec::new();
        for row in res {
            let row = row.map_err(|e| DatabaseError::RowConvertError(e.to_string()));
            vec.push(row?);
        }
        processor(vec)
    }

    async fn execute(&self, conn: Arc<Mutex<Self::Conn>>, sql: &str, params: &Vec<ParamValue>) -> Result<u64, DatabaseError> {
        let mut vec = Vec::new();
        for param in params.iter() {
            vec.push(param_value_to_value(param)?);
        }
        let sql = sql.to_string();
        // 影响行数只写在 OK 包里：先认出 DML，取不到行时才去读 affected_rows
        let upper = sql.trim_start().to_ascii_uppercase();
        let is_dml = ["INSERT", "UPDATE", "DELETE", "REPLACE"]
            .iter()
            .any(|head| upper.starts_with(head));
        let mut conn = conn.lock().await;
        let res:Option<Value> = conn.exec_first(sql, Params::Positional(vec)).map_err(|e| DatabaseError::ConvertError(e.to_string())).await?;
        if let Some(value) = res {
            // 有结果集：沿用旧语义，取第一行第一列
            return Ok(value_to_param_value(value)?.into());
        }
        if is_dml {
            // DML 没有结果集：旧实现在这里恒返 0，update / delete / insert_batch 的条数一直不可信
            Ok(conn.affected_rows())
        } else {
            // 返回空集的 SELECT 等：affected_rows 读到的可能是上一条语句残留的 OK 包，照旧给 0
            Ok(0)
        }
    }


    fn get_conn_ref(&self)-> Result<Arc<Mutex<Self::Conn>>,DatabaseError> {
        let c = MYSQL_CONN_REGISTER.try_get();
        if c.is_err() {
            return Err(DatabaseError::AccessError("MYSQL_CONN_REGISTER is not set".to_string()));
        }
        Ok(c.unwrap())
    }

    async fn get_conn(&self) -> Result<Self::Conn,DatabaseError> {
        let db_name = get_datasource_name();
        info!("get_conn: {}", db_name);
        let db_manager = DbManager::<Pool>::get_instance(db_name.as_str()).unwrap();
        let pool = db_manager.get_pool();
        let conn = pool.get_conn().await. map_err(|e| DatabaseError::ConnectCanNotGetError(e.to_string()))?;
        Ok(conn)
    }

    async fn start_transaction(&self) -> Result<(), DatabaseError> {
        let conn = self.get_conn_ref()?;
        let mut conn = conn.lock().await;
        conn.query_drop("BEGIN").map_err(|e| DatabaseError::ExecuteError(e.to_string())).await?;
        Ok(())
    }

    async fn commit(&self) -> Result<(), DatabaseError> {
        let conn = self.get_conn_ref()?;
        let mut conn = conn.lock().await;
        conn.query_drop("COMMIT").map_err(|e| DatabaseError::ExecuteError(e.to_string())).await?;
        Ok(())
    }

    async fn rollback(&self) -> Result<(), DatabaseError> {
        let conn = self.get_conn_ref()?;
        let mut conn = conn.lock().await;
        conn.query_drop("ROLLBACK").map_err(|e| DatabaseError::ExecuteError(e.to_string())).await?;
        Ok(())
    }

    async fn transaction_basic_exec<F, T, Fut>(&self, func: F) -> Result<T, DatabaseError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output=Result<T, DatabaseError>>
    {
        with_conn_scope!(MYSQL_CONN_REGISTER, self, func)
    }

}

fn param_value_to_value(val: &ParamValue) -> Result<Value, DatabaseError> {
    match val {
        ParamValue::U64(x)=>Ok(Value::UInt(*x)),
        ParamValue::U8(x)=>Ok(Value::UInt(*x as u64)),
        ParamValue::U16(x)=>Ok(Value::UInt(*x as u64)),
        ParamValue::U32(x)=>Ok(Value::UInt(*x as u64)),
        ParamValue::I8(x)=>Ok(Value::Int(*x as i64)),
        ParamValue::I16(x)=>Ok(Value::Int(*x as i64)),
        ParamValue::I32(x)=>Ok(Value::Int(*x as i64)),
        ParamValue::I64(x)=>Ok(Value::Int(*x)),
        ParamValue::F32(x)=>{Ok(Value::Float(*x))},
        ParamValue::F64(x)=>{Ok(Value::Double(*x))}
        ParamValue::Blob(x)=>{Ok(Value::Bytes(x.to_vec()))}
        ParamValue::String(x)=>{Ok(Value::Bytes(x.to_string().into_bytes()))}
        ParamValue::DateTime(x)=>{
            Ok(Value::Date(
                x.year() as u16,
                x.month() as u8,
                x.day() as u8,
                x.hour() as u8,
                x.minute() as u8,
                x.second() as u8,
                x.nanosecond()/ 1000u32,
            ))
        }
        ParamValue::Decimal(x)=>{Ok(x.into())}
        ParamValue::Null=>Ok(Value::NULL),
        _=>Err(DatabaseError::ConvertError("Unsupported parameter type".to_string()))
    }
}

fn value_to_param_value(value: Value) -> Result<ParamValue, DatabaseError> {
    match value {
        Value::Int(v) => Ok(ParamValue::I64(v)),
        Value::UInt(v) => Ok(ParamValue::U64(v)),
        Value::Float(v) => Ok(ParamValue::F32(v)),
        Value::Double(v) => Ok(ParamValue::F64(v)),
        Value::Bytes(v) => {
            if let Ok(s) = std::str::from_utf8(&v) {
                return Ok(ParamValue::String(s.to_string()));
            }
            Ok(ParamValue::Blob(v))
        },
        Value::Date(year, month, day, hour, minutes, seconds, micro) => Ok(ParamValue::DateTime(time_util::create_datetime_local(
            year as i32, month as u32, day as u32, hour as u32, minutes as u32, seconds as u32, micro
        ))),
        Value::Time(is_negative, days, hours, minutes, seconds, micro_seconds) => {
            let duration_micros = days as u64 * 24 * 60 * 60 * 1_000_000
                + hours as u64 * 60 * 60 * 1_000_000
                + minutes as u64 * 60 * 1_000_000
                + seconds as u64 * 1_000_000
                + micro_seconds as u64;
            if is_negative {
                return Ok(ParamValue::I64(0 - duration_micros as i64));
            }
            Ok(ParamValue::I64(duration_micros as i64))
        },
        Value::NULL => Ok(ParamValue::Null),
    }
}
