use bytes::BytesMut;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::base::param::ParamValue;
use huiyu_db_mapper_core::pool::datasource::get_datasource_name;
use huiyu_db_mapper_core::pool::db_manager::DbManager;
use huiyu_db_mapper_core::sql::executor::{Executor, PlaceholderStyle, RowType};
use huiyu_db_mapper_core::with_conn_scope;
use rust_decimal::Decimal;
use std::error::Error;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::task_local;
use tokio_kingbase::Row;
use tokio_kingbase::types::{FromSql, IsNull, ToSql, Type};

use super::kingbase_manager::{KingbaseObject, KingbasePool};

task_local! {
    pub static KINGBASE_CONN_REGISTER: Arc<Mutex<KingbaseObject>>;
}

#[derive(Clone)]
pub struct KingbaseSqlExecutor;
// 全局单例
pub const KINGBASE_SQL_EXECUTOR: KingbaseSqlExecutor = KingbaseSqlExecutor;

pub struct KingbaseRow {
    row: Row,
}

impl RowType for KingbaseRow {
    fn col_to_v_by_index(&self, col_index: usize) -> Result<ParamValue, DatabaseError> {
        let v = self
            .row
            .try_get::<usize, ParamValueWrapper>(col_index)
            .map_err(|e| {
                DatabaseError::RowConvertError(format!("column {}: {:?}", col_index, e))
            })?;
        Ok(v.0)
    }

    fn col_to_v_by_name(&self, col_name: &str) -> Result<ParamValue, DatabaseError> {
        let v = self
            .row
            .try_get::<&str, ParamValueWrapper>(col_name)
            .map_err(|e| DatabaseError::RowConvertError(format!("column {}: {:?}", col_name, e)))?;
        Ok(v.0)
    }
}

impl Executor for KingbaseSqlExecutor {
    type Row<'a> = KingbaseRow;
    type Conn = KingbaseObject;

    /// 原生驱动支持 `$1, $2, ...` 序号绑定；core 会在下发前统一完成 `?` → `$n` 翻译。
    fn placeholder_style(&self) -> PlaceholderStyle {
        PlaceholderStyle::PostgresDollar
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
        let sql = self.placeholder_style().translate(sql, params.len());
        let sql_values = ParamValueWrapper::convert_param_values(params)?;
        let param_refs: Vec<&(dyn ToSql + Sync)> = sql_values
            .iter()
            .map(|v| v as &(dyn ToSql + Sync))
            .collect();

        let conn = conn.lock().await;
        let rows = conn
            .query(sql.as_str(), &param_refs)
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Query Sql Error: {:?}", e)))?;
        let results = rows
            .iter()
            .map(|row| mapper(&KingbaseRow { row: row.clone() }))
            .collect::<Result<Vec<_>, _>>()?;
        processor(results)
    }

    async fn execute(
        &self,
        conn: Arc<Mutex<Self::Conn>>,
        sql: &str,
        params: &Vec<ParamValue>,
    ) -> Result<u64, DatabaseError> {
        let sql = self.placeholder_style().translate(sql, params.len());
        let sql_values = ParamValueWrapper::convert_param_values(params)?;
        let param_refs: Vec<&(dyn ToSql + Sync)> = sql_values
            .iter()
            .map(|v| v as &(dyn ToSql + Sync))
            .collect();

        let conn = conn.lock().await;
        conn.execute(sql.as_str(), &param_refs)
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Execute Sql Error: {:?}", e)))
    }

    fn get_conn_ref(&self) -> Result<Arc<Mutex<KingbaseObject>>, DatabaseError> {
        let c = KINGBASE_CONN_REGISTER.try_get();
        if c.is_err() {
            return Err(DatabaseError::AccessError(
                "KINGBASE_CONN_REGISTER is not set".to_string(),
            ));
        }
        Ok(c.unwrap())
    }

    async fn get_conn(&self) -> Result<Self::Conn, DatabaseError> {
        DbManager::<KingbasePool>::get_instance(get_datasource_name().as_str())?
            .get_pool()
            .get()
            .await
            .map_err(|e| DatabaseError::ConnectCanNotGetError(format!("{:?}", e)))
    }

    async fn start_transaction(&self) -> Result<(), DatabaseError> {
        let conn = self.get_conn_ref()?;
        let conn = conn.lock().await;
        conn.batch_execute("BEGIN")
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Begin Transaction Error: {:?}", e)))
    }

    async fn commit(&self) -> Result<(), DatabaseError> {
        let conn = self.get_conn_ref()?;
        let conn = conn.lock().await;
        conn.batch_execute("COMMIT")
            .await
            .map_err(|e| DatabaseError::ExecuteError(format!("Commit Transaction Error: {:?}", e)))
    }

    async fn rollback(&self) -> Result<(), DatabaseError> {
        let conn = self.get_conn_ref()?;
        let conn = conn.lock().await;
        conn.batch_execute("ROLLBACK").await.map_err(|e| {
            DatabaseError::ExecuteError(format!("Rollback Transaction Error: {:?}", e))
        })
    }

    async fn transaction_basic_exec<F, T, Fut>(&self, func: F) -> Result<T, DatabaseError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, DatabaseError>>,
    {
        with_conn_scope!(KINGBASE_CONN_REGISTER, self, func)
    }
}

/// 结果集列值解码 / SQL 绑定参数的统一包装，屏蔽 `tokio-kingbase` 的类型系统差异。
#[derive(Debug)]
struct ParamValueWrapper(ParamValue);

fn naive_to_local(naive: NaiveDateTime) -> ParamValue {
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => ParamValue::DateTime(dt),
        chrono::LocalResult::Ambiguous(dt1, _) => ParamValue::DateTime(dt1),
        chrono::LocalResult::None => ParamValue::Null,
    }
}

impl<'a> FromSql<'a> for ParamValueWrapper {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        // 通过各类型的 accepts 判定，兼容 KingbaseES 的 PG / Oracle / MySQL / SQLServer 兼容模式类型表。
        if <Vec<u8> as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::Blob(Vec::<u8>::from_sql(ty, raw)?)));
        }
        if <i64 as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::I64(i64::from_sql(ty, raw)?)));
        }
        if <i32 as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::I32(i32::from_sql(ty, raw)?)));
        }
        if <i16 as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::I16(i16::from_sql(ty, raw)?)));
        }
        if <i8 as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::I8(i8::from_sql(ty, raw)?)));
        }
        if <bool as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::Bool(bool::from_sql(ty, raw)?)));
        }
        if <f32 as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::F32(f32::from_sql(ty, raw)?)));
        }
        if <f64 as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::F64(f64::from_sql(ty, raw)?)));
        }
        if <Decimal as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::Decimal(Decimal::from_sql(ty, raw)?)));
        }
        if <DateTime<Local> as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::DateTime(DateTime::<Local>::from_sql(
                ty, raw,
            )?)));
        }
        if <NaiveDateTime as FromSql>::accepts(ty) {
            return Ok(Self(naive_to_local(NaiveDateTime::from_sql(ty, raw)?)));
        }
        if <NaiveDate as FromSql>::accepts(ty) {
            let date = NaiveDate::from_sql(ty, raw)?;
            let naive = date.and_hms_opt(0, 0, 0).unwrap_or_default();
            return Ok(Self(naive_to_local(naive)));
        }
        if <String as FromSql>::accepts(ty) {
            return Ok(Self(ParamValue::String(String::from_sql(ty, raw)?)));
        }
        if *ty == Type::VOID {
            return Ok(Self(ParamValue::Null));
        }
        // 未纳入类型表的扩展类型：按 UTF-8 文本或原始字节兜底，避免单个未知列让整条查询失败。
        match std::str::from_utf8(raw) {
            Ok(s) => Ok(Self(ParamValue::String(s.to_string()))),
            Err(_) => Ok(Self(ParamValue::Blob(raw.to_vec()))),
        }
    }

    fn from_sql_null(_: &Type) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Self(ParamValue::Null))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

fn write_int(
    value: i64,
    ty: &Type,
    out: &mut BytesMut,
) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
    if <i64 as ToSql>::accepts(ty) {
        value.to_sql(ty, out)
    } else if <i32 as ToSql>::accepts(ty) {
        (value as i32).to_sql(ty, out)
    } else if <i16 as ToSql>::accepts(ty) {
        (value as i16).to_sql(ty, out)
    } else if <i8 as ToSql>::accepts(ty) {
        (value as i8).to_sql(ty, out)
    } else if <Decimal as ToSql>::accepts(ty) {
        Decimal::from(value).to_sql(ty, out)
    } else if <f64 as ToSql>::accepts(ty) {
        (value as f64).to_sql(ty, out)
    } else {
        value.to_sql(ty, out)
    }
}

impl ToSql for ParamValueWrapper {
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        match &self.0 {
            ParamValue::Null => Ok(IsNull::Yes),
            ParamValue::I64(v) => write_int(*v, ty, out),
            ParamValue::I32(v) => write_int(*v as i64, ty, out),
            ParamValue::I16(v) => write_int(*v as i64, ty, out),
            ParamValue::I8(v) => write_int(*v as i64, ty, out),
            ParamValue::U64(v) => write_int(*v as i64, ty, out),
            ParamValue::U32(v) => write_int(*v as i64, ty, out),
            ParamValue::U16(v) => write_int(*v as i64, ty, out),
            ParamValue::U8(v) => write_int(*v as i64, ty, out),
            ParamValue::String(v) => v.to_sql(ty, out),
            ParamValue::F32(v) => v.to_sql(ty, out),
            ParamValue::F64(v) => v.to_sql(ty, out),
            ParamValue::Bool(v) => v.to_sql(ty, out),
            ParamValue::Blob(v) => v.to_sql(ty, out),
            ParamValue::Clob(v) => String::from_utf8_lossy(v).to_sql(ty, out),
            ParamValue::DateTime(v) => v.to_sql(ty, out),
            ParamValue::Decimal(v) => v.to_sql(ty, out),
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    fn to_sql_checked(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        self.to_sql(ty, out)
    }
}

impl ParamValueWrapper {
    fn convert_param_values(
        param_values: &Vec<ParamValue>,
    ) -> Result<Vec<ParamValueWrapper>, DatabaseError> {
        param_values
            .iter()
            .map(|param_value| match param_value {
                ParamValue::U64(x) => Ok(Self(ParamValue::I64(*x as i64))),
                ParamValue::U32(x) => Ok(Self(ParamValue::I32(*x as i32))),
                ParamValue::U16(x) => Ok(Self(ParamValue::I16(*x as i16))),
                ParamValue::U8(x) => Ok(Self(ParamValue::I16(*x as i16))),
                ParamValue::I64(x) => Ok(Self(ParamValue::I64(*x))),
                ParamValue::I32(x) => Ok(Self(ParamValue::I32(*x))),
                ParamValue::I16(x) => Ok(Self(ParamValue::I16(*x))),
                ParamValue::I8(x) => Ok(Self(ParamValue::I16(*x as i16))),
                ParamValue::String(x) => Ok(Self(ParamValue::String(x.to_string()))),
                ParamValue::F32(x) => Ok(Self(ParamValue::F32(*x))),
                ParamValue::F64(x) => Ok(Self(ParamValue::F64(*x))),
                ParamValue::Bool(x) => Ok(Self(ParamValue::Bool(*x))),
                ParamValue::Blob(x) => Ok(Self(ParamValue::Blob(x.to_vec()))),
                ParamValue::Clob(x) => Ok(Self(ParamValue::String(
                    String::from_utf8_lossy(x).into_owned(),
                ))),
                ParamValue::DateTime(x) => Ok(Self(ParamValue::DateTime(*x))),
                ParamValue::Decimal(x) => Ok(Self(ParamValue::Decimal(*x))),
                ParamValue::Null => Ok(Self(ParamValue::Null)),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_kingbase::types::Type;

    #[test]
    fn null_param_is_encoded_as_is_null() {
        let wrapper = ParamValueWrapper(ParamValue::Null);
        let mut out = BytesMut::new();
        assert!(matches!(
            wrapper.to_sql(&Type::INT4, &mut out).unwrap(),
            IsNull::Yes
        ));
        assert!(out.is_empty());
    }

    #[test]
    fn int_param_is_encoded_by_target_type() {
        let wrapper = ParamValueWrapper(ParamValue::I64(42));
        let mut out = BytesMut::new();
        wrapper.to_sql(&Type::INT4, &mut out).unwrap();
        assert_eq!(out.as_ref(), &42i32.to_be_bytes());
    }

    #[test]
    fn string_param_is_encoded_as_utf8() {
        let wrapper = ParamValueWrapper(ParamValue::String("kingbase".to_string()));
        let mut out = BytesMut::new();
        wrapper.to_sql(&Type::TEXT, &mut out).unwrap();
        assert_eq!(out.as_ref(), b"kingbase");
    }
}
