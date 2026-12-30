use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use dm_rust::{Column, Date, DateTime, Decimal as DmDecimal, Row, Time, Value};
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::base::param::ParamValue;
use huiyu_db_mapper_core::pool::datasource::get_datasource_name;
use huiyu_db_mapper_core::pool::db_manager::DbManager;
use huiyu_db_mapper_core::sql::executor::{Executor, PlaceholderStyle, RowType};
use huiyu_db_mapper_core::with_conn_scope;
use rust_decimal::Decimal;
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::task_local;

use super::dameng_manager::{DamengObject, DamengPool};

task_local! {
    pub static DAMENG_CONN_REGISTER: Arc<Mutex<DamengObject>>;
}

#[derive(Clone)]
pub struct DamengSqlExecutor;
pub const DAMENG_SQL_EXECUTOR: DamengSqlExecutor = DamengSqlExecutor;

pub struct DamengRow {
    row: Row,
}

impl RowType for DamengRow {
    fn col_to_v_by_index(&self, col_index: usize) -> Result<ParamValue, DatabaseError> {
        let value = self.row.values.get(col_index).ok_or_else(|| {
            DatabaseError::RowConvertError(format!("column index {} out of range", col_index))
        })?;
        value_to_param(value)
    }

    fn col_to_v_by_name(&self, col_name: &str) -> Result<ParamValue, DatabaseError> {
        let idx = find_column(&self.row.columns, col_name).ok_or_else(|| {
            DatabaseError::RowConvertError(format!("column {} not found", col_name))
        })?;
        value_to_param(&self.row.values[idx])
    }
}

fn find_column(columns: &[Column], name: &str) -> Option<usize> {
    columns
        .iter()
        .position(|col| col.name.eq_ignore_ascii_case(name))
}

impl Executor for DamengSqlExecutor {
    type Row<'a> = DamengRow;
    type Conn = DamengObject;

    /// DM8 原生 `?` 占位符；core 的占位符翻译在本方言下为 no-op。
    fn placeholder_style(&self) -> PlaceholderStyle {
        PlaceholderStyle::QMark
    }

    async fn query<T, R, F, Q>(
        &self,
        conn: Arc<Mutex<Self::Conn>>,
        sql: &str,
        params: &Vec<ParamValue>,
        mapper: F,
        processor: Q,
    ) -> Result<R, DatabaseError>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: for<'a> Fn(&Self::Row<'a>) -> Result<T, DatabaseError> + Send + 'static,
        Q: FnOnce(Vec<T>) -> Result<R, DatabaseError> + Send + 'static,
    {
        let values = param_to_values(params);
        let mut conn = conn.lock().await;
        let result = conn
            .query(sql, &values)
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Query Sql Error: {:?}", e)))?;
        let results = result
            .rows
            .iter()
            .map(|row| mapper(&DamengRow { row: row.clone() }))
            .collect::<Result<Vec<_>, _>>()?;
        processor(results)
    }

    async fn execute(
        &self,
        conn: Arc<Mutex<Self::Conn>>,
        sql: &str,
        params: &Vec<ParamValue>,
    ) -> Result<u64, DatabaseError> {
        let values = param_to_values(params);
        let mut conn = conn.lock().await;
        let result = conn
            .execute(sql, &values)
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Execute Sql Error: {:?}", e)))?;
        Ok(result.rows_affected.max(0) as u64)
    }

    fn get_conn_ref(&self) -> Result<Arc<Mutex<DamengObject>>, DatabaseError> {
        DAMENG_CONN_REGISTER
            .try_get()
            .map_err(|_| DatabaseError::AccessError("DAMENG_CONN_REGISTER is not set".to_string()))
    }

    async fn get_conn(&self) -> Result<Self::Conn, DatabaseError> {
        DbManager::<DamengPool>::get_instance(get_datasource_name().as_str())?
            .get_pool()
            .get()
            .await
            .map_err(|e| DatabaseError::ConnectCanNotGetError(format!("{:?}", e)))
    }

    async fn start_transaction(&self) -> Result<(), DatabaseError> {
        self.get_conn_ref()?
            .lock()
            .await
            .begin()
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Begin Transaction Error: {:?}", e)))
    }

    async fn commit(&self) -> Result<(), DatabaseError> {
        self.get_conn_ref()?
            .lock()
            .await
            .commit()
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Commit Transaction Error: {:?}", e)))
    }

    async fn rollback(&self) -> Result<(), DatabaseError> {
        self.get_conn_ref()?
            .lock()
            .await
            .rollback()
            .await
            .map_err(|e| {
                DatabaseError::ExecuteError(format!("Rollback Transaction Error: {:?}", e))
            })
    }

    async fn transaction_basic_exec<F, T, Fut>(&self, func: F) -> Result<T, DatabaseError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, DatabaseError>>,
    {
        with_conn_scope!(DAMENG_CONN_REGISTER, self, func)
    }
}

/// 将驱动返回的值解码为框架的 `ParamValue`。
fn value_to_param(value: &Value) -> Result<ParamValue, DatabaseError> {
    Ok(match value {
        Value::Null | Value::Lob(_) => ParamValue::Null,
        Value::Bool(v) => ParamValue::Bool(*v),
        Value::TinyInt(v) => ParamValue::I8(*v),
        Value::SmallInt(v) => ParamValue::I16(*v),
        Value::Int(v) => ParamValue::I32(*v),
        Value::BigInt(v) => ParamValue::I64(*v),
        Value::Float(v) => ParamValue::F32(*v),
        Value::Double(v) => ParamValue::F64(*v),
        Value::Decimal(v) => {
            let dec = Decimal::from_str(&v.to_string()).map_err(|e| {
                DatabaseError::RowConvertError(format!("invalid decimal {}: {}", v, e))
            })?;
            ParamValue::Decimal(dec)
        }
        Value::String(v) => ParamValue::String(v.clone()),
        Value::Bytes(v) => ParamValue::Blob(v.to_vec()),
        Value::Date(v) => dm_date_to_param(v),
        Value::Time(v) => dm_time_to_param(v),
        Value::DateTime(v) => dm_datetime_to_param(v),
        Value::IntervalYm(v) => ParamValue::String(v.to_string()),
        Value::IntervalDt(v) => ParamValue::String(v.to_string()),
    })
}

fn naive_to_local(naive: chrono::NaiveDateTime) -> ParamValue {
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => ParamValue::DateTime(dt),
        chrono::LocalResult::Ambiguous(dt, _) => ParamValue::DateTime(dt),
        chrono::LocalResult::None => ParamValue::String(naive.to_string()),
    }
}

fn dm_date_to_param(d: &Date) -> ParamValue {
    match NaiveDate::from_ymd_opt(d.year, d.month as u32, d.day as u32) {
        Some(date) => naive_to_local(date.and_hms_opt(0, 0, 0).unwrap_or_default()),
        None => ParamValue::String(d.to_string()),
    }
}

fn dm_time_to_param(t: &Time) -> ParamValue {
    match NaiveTime::from_hms_nano_opt(t.hour as u32, t.minute as u32, t.second as u32, t.nanos) {
        Some(time) => {
            let date = Local::now().date_naive();
            naive_to_local(date.and_time(time))
        }
        None => ParamValue::String(t.to_string()),
    }
}

fn dm_datetime_to_param(dt: &DateTime) -> ParamValue {
    let date = match NaiveDate::from_ymd_opt(dt.date.year, dt.date.month as u32, dt.date.day as u32)
    {
        Some(d) => d,
        None => return ParamValue::String(dt.to_string()),
    };
    let time = match NaiveTime::from_hms_nano_opt(
        dt.time.hour as u32,
        dt.time.minute as u32,
        dt.time.second as u32,
        dt.time.nanos,
    ) {
        Some(t) => t,
        None => return ParamValue::String(dt.to_string()),
    };
    naive_to_local(date.and_time(time))
}

fn param_to_values(params: &Vec<ParamValue>) -> Vec<Value> {
    params.iter().map(param_to_value).collect()
}

/// 将框架的 `ParamValue` 编码为 `dm-rust` 绑定的 `Value`。
fn param_to_value(param: &ParamValue) -> Value {
    match param {
        ParamValue::Null => Value::Null,
        ParamValue::Bool(v) => Value::Bool(*v),
        ParamValue::I8(v) => Value::TinyInt(*v),
        ParamValue::I16(v) => Value::SmallInt(*v),
        ParamValue::I32(v) => Value::Int(*v),
        ParamValue::I64(v) => Value::BigInt(*v),
        ParamValue::U8(v) => Value::SmallInt(*v as i16),
        ParamValue::U16(v) => Value::Int(*v as i32),
        ParamValue::U32(v) => Value::BigInt(*v as i64),
        ParamValue::U64(v) => {
            if *v <= i64::MAX as u64 {
                Value::BigInt(*v as i64)
            } else {
                Value::Decimal(DmDecimal::from_i64(i64::MAX))
            }
        }
        ParamValue::F32(v) => Value::Float(*v),
        ParamValue::F64(v) => Value::Double(*v),
        ParamValue::String(v) => Value::String(v.clone()),
        ParamValue::Blob(v) => Value::from(v.clone()),
        ParamValue::Clob(v) => Value::String(String::from_utf8_lossy(v).into_owned()),
        ParamValue::Decimal(v) => match DmDecimal::from_str(&v.to_string()) {
            Ok(d) => Value::Decimal(d),
            Err(_) => Value::String(v.to_string()),
        },
        ParamValue::DateTime(v) => {
            let local = v.with_timezone(&Local);
            Value::DateTime(DateTime {
                date: Date {
                    year: local.year(),
                    month: local.month() as u8,
                    day: local.day() as u8,
                },
                time: Time {
                    hour: local.hour() as u8,
                    minute: local.minute() as u8,
                    second: local.second() as u8,
                    nanos: local.nanosecond(),
                    tz: None,
                },
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str) -> Column {
        Column {
            name: name.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn column_lookup_is_case_insensitive() {
        let cols = vec![column("ID"), column("UserName")];
        assert_eq!(find_column(&cols, "id"), Some(0));
        assert_eq!(find_column(&cols, "username"), Some(1));
        assert_eq!(find_column(&cols, "missing"), None);
    }

    #[test]
    fn param_value_round_trip() {
        let cases = vec![
            ParamValue::Null,
            ParamValue::Bool(true),
            ParamValue::I8(-8),
            ParamValue::I16(-16),
            ParamValue::I32(-32),
            ParamValue::I64(-64),
            ParamValue::F32(1.5),
            ParamValue::F64(2.25),
            ParamValue::String("达梦".to_string()),
            ParamValue::Blob(vec![1, 2, 3]),
            ParamValue::Decimal(Decimal::from_str("123.45").unwrap()),
        ];
        for expected in cases {
            let v = param_to_value(&expected);
            assert_eq!(
                format!("{:?}", value_to_param(&v).unwrap()),
                format!("{:?}", expected),
                "failed for {:?}",
                expected
            );
        }
    }

    #[test]
    fn date_time_values_decode() {
        let dt = DateTime {
            date: Date {
                year: 2026,
                month: 12,
                day: 30,
            },
            time: Time {
                hour: 10,
                minute: 25,
                second: 8,
                nanos: 0,
                tz: None,
            },
        };
        match value_to_param(&Value::DateTime(dt)).unwrap() {
            ParamValue::DateTime(v) => {
                let local = v.with_timezone(&Local);
                assert_eq!(local.year(), 2026);
                assert_eq!(local.month(), 12);
                assert_eq!(local.day(), 30);
                assert_eq!(local.hour(), 10);
            }
            other => panic!("unexpected {:?}", other),
        }
    }
}
