use bytes::{Buf, BufMut, BytesMut};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::base::param::ParamValue;
use huiyu_db_mapper_core::pool::datasource::get_datasource_name;
use huiyu_db_mapper_core::pool::db_manager::DbManager;
use huiyu_db_mapper_core::sql::executor::{Executor, PlaceholderStyle, RowType};
use huiyu_db_mapper_core::with_conn_scope;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::error::Error;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::task_local;
use tokio_gaussdb::Row;
use tokio_gaussdb::types::{FromSql, IsNull, ToSql, Type};

use super::gaussdb_manager::{GaussDbObject, GaussDbPool};

task_local! {
    pub static GAUSSDB_CONN_REGISTER: Arc<Mutex<GaussDbObject>>;
}

#[derive(Clone)]
pub struct GaussDbSqlExecutor;
// 全局单例
pub const GAUSSDB_SQL_EXECUTOR: GaussDbSqlExecutor = GaussDbSqlExecutor;

pub struct GaussDbRow {
    row: Row,
}

impl RowType for GaussDbRow {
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

impl Executor for GaussDbSqlExecutor {
    type Row<'a> = GaussDbRow;
    type Conn = GaussDbObject;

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
            .map(|row| mapper(&GaussDbRow { row: row.clone() }))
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

    fn get_conn_ref(&self) -> Result<Arc<Mutex<GaussDbObject>>, DatabaseError> {
        let c = GAUSSDB_CONN_REGISTER.try_get();
        if c.is_err() {
            return Err(DatabaseError::AccessError(
                "GAUSSDB_CONN_REGISTER is not set".to_string(),
            ));
        }
        Ok(c.unwrap())
    }

    async fn get_conn(&self) -> Result<Self::Conn, DatabaseError> {
        DbManager::<GaussDbPool>::get_instance(get_datasource_name().as_str())?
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
        with_conn_scope!(GAUSSDB_CONN_REGISTER, self, func)
    }
}

/// 结果集列值解码 / SQL 绑定参数的统一包装，屏蔽 `tokio-gaussdb` 的类型系统差异。
#[derive(Debug)]
struct ParamValueWrapper(ParamValue);

fn naive_to_local(naive: NaiveDateTime) -> ParamValue {
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => ParamValue::DateTime(dt),
        chrono::LocalResult::Ambiguous(dt1, _) => ParamValue::DateTime(dt1),
        chrono::LocalResult::None => ParamValue::Null,
    }
}

fn is_numeric(ty: &Type) -> bool {
    *ty == Type::NUMERIC || ty.name() == "numeric"
}

impl<'a> FromSql<'a> for ParamValueWrapper {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        // `gaussdb-types` 未内置 rust_decimal，NUMERIC 需按 PG 二进制格式手工解码。
        if is_numeric(ty) {
            let text = numeric_to_string(raw)?;
            let decimal = Decimal::from_str_exact(&text)
                .or_else(|error| {
                    if text.contains('.') {
                        Decimal::from_str_exact(text.trim_end_matches('0').trim_end_matches('.'))
                    } else {
                        Err(error)
                    }
                })
                .map_err(|error| {
                    format!("NUMERIC value cannot be represented exactly as Decimal: {error}")
                })?;
            return Ok(Self(ParamValue::Decimal(decimal)));
        }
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
    } else if is_numeric(ty) {
        decimal_to_sql(&Decimal::from(value), ty, out)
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
            ParamValue::Decimal(v) => decimal_to_sql(v, ty, out),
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

// ---------------------------------------------------------------------------
// PG / GaussDB NUMERIC 二进制协议编解码（gaussdb-types 未提供 rust_decimal 实现）
// ---------------------------------------------------------------------------

const SIGN_POS: u16 = 0x0000;
const SIGN_NEG: u16 = 0x4000;
const SIGN_NAN: u16 = 0xC000;
const SIGN_PINF: u16 = 0xD000;
const SIGN_NINF: u16 = 0xF000;
const MAX_DSCALE: i16 = 0x3FFF;

fn numeric_to_string(mut raw: &[u8]) -> Result<String, Box<dyn Error + Sync + Send>> {
    if raw.len() < 8 {
        return Err("invalid NUMERIC value".into());
    }
    let ndigits = raw.get_i16();
    let weight = raw.get_i16();
    let sign = raw.get_u16();
    let dscale = raw.get_i16();
    if ndigits < 0 || raw.len() != ndigits as usize * 2 {
        return Err("invalid NUMERIC value".into());
    }
    if !(0..=MAX_DSCALE).contains(&dscale) {
        return Err("NUMERIC scale out of range".into());
    }
    if sign == SIGN_NAN {
        return Err("NaN NUMERIC values are not supported for Decimal".into());
    }
    if matches!(sign, SIGN_PINF | SIGN_NINF) {
        return Err("Infinity NUMERIC values are not supported for Decimal".into());
    }
    if sign != SIGN_POS && sign != SIGN_NEG {
        return Err("invalid NUMERIC sign".into());
    }

    let mut digits = Vec::with_capacity(ndigits as usize);
    for _ in 0..ndigits {
        let digit = raw.get_i16();
        if !(0..10000).contains(&digit) {
            return Err("invalid NUMERIC digit".into());
        }
        digits.push(digit);
    }

    let dscale = dscale as usize;
    if digits.is_empty() {
        let mut text = String::from("0");
        append_fractional_scale(&mut text, dscale);
        return Ok(text);
    }

    let decimal_groups = i32::from(weight) + 1;
    let mut text = String::new();
    if sign == SIGN_NEG {
        text.push('-');
    }
    if decimal_groups <= 0 {
        text.push('0');
    } else {
        let groups = usize::try_from(decimal_groups).map_err(|_| "invalid NUMERIC weight")?;
        for i in 0..groups {
            match digits.get(i) {
                Some(digit) if i == 0 => text.push_str(&digit.to_string()),
                Some(digit) => text.push_str(&format!("{digit:04}")),
                None => text.push_str("0000"),
            }
        }
    }

    let mut fractional = String::new();
    if decimal_groups < 0 {
        for _ in 0..-decimal_groups {
            fractional.push_str("0000");
        }
    }
    let start = decimal_groups.max(0) as usize;
    for digit in digits.iter().skip(start) {
        fractional.push_str(&format!("{digit:04}"));
    }
    if fractional.len() > dscale && fractional.as_bytes()[dscale..].iter().any(|&b| b != b'0') {
        return Err("NUMERIC fractional digits exceed declared scale".into());
    }
    fractional.truncate(dscale);
    while fractional.len() < dscale {
        fractional.push('0');
    }
    if dscale > 0 {
        text.push('.');
        text.push_str(&fractional);
    }
    Ok(text)
}

fn append_fractional_scale(text: &mut String, scale: usize) {
    if scale > 0 {
        text.push('.');
        text.extend(std::iter::repeat_n('0', scale));
    }
}

fn write_decimal(value: &Decimal, out: &mut BytesMut) -> Result<(), Box<dyn Error + Sync + Send>> {
    let mut text = value.to_string();
    let sign = if text.starts_with('-') {
        text.remove(0);
        SIGN_NEG
    } else {
        SIGN_POS
    };

    let (integer, fractional) = match text.split_once('.') {
        Some((integer, fractional)) => (integer, fractional),
        None => (text.as_str(), ""),
    };
    if !integer.bytes().all(|b| b.is_ascii_digit())
        || !fractional.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("invalid DECIMAL value".into());
    }
    if fractional.len() > MAX_DSCALE as usize {
        return Err("NUMERIC scale out of range".into());
    }
    let dscale = fractional.len() as i16;
    let integer = integer.trim_start_matches('0');
    let integer_groups = integer.len().div_ceil(4);
    let coefficient = format!("{integer}{fractional}");
    let mut groups: Vec<i16> = Vec::new();
    if coefficient.trim_matches('0').is_empty() {
        out.put_i16(0);
        out.put_i16(0);
        out.put_u16(SIGN_POS);
        out.put_i16(dscale);
        return Ok(());
    }
    if integer_groups > 0 {
        let mut integer_padded = String::new();
        integer_padded.extend(std::iter::repeat_n('0', integer_groups * 4 - integer.len()));
        integer_padded.push_str(integer);
        let first_len = match integer_padded.len() % 4 {
            0 => 4,
            len => len,
        };
        groups.push(integer_padded[..first_len].parse()?);
        for chunk in integer_padded.as_bytes()[first_len..].chunks(4) {
            groups.push(std::str::from_utf8(chunk)?.parse()?);
        }
    }

    let mut fractional = fractional.to_owned();
    let padding = (4 - fractional.len() % 4) % 4;
    fractional.extend(std::iter::repeat_n('0', padding));
    for chunk in fractional.as_bytes().chunks(4) {
        groups.push(std::str::from_utf8(chunk)?.parse()?);
    }

    let mut weight = if integer_groups == 0 {
        -1
    } else {
        i16::try_from(integer_groups - 1).map_err(|_| "NUMERIC weight out of range")?
    };
    while groups.first() == Some(&0) {
        groups.remove(0);
        weight = weight.checked_sub(1).ok_or("NUMERIC weight out of range")?;
    }
    while groups.last() == Some(&0) {
        groups.pop();
    }
    if groups.is_empty() {
        weight = 0;
    }

    out.put_i16(i16::try_from(groups.len()).map_err(|_| "too many NUMERIC digits")?);
    out.put_i16(weight);
    out.put_u16(sign);
    out.put_i16(dscale);
    for digit in groups {
        out.put_i16(digit);
    }
    Ok(())
}

fn decimal_to_sql(
    value: &Decimal,
    ty: &Type,
    out: &mut BytesMut,
) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
    if is_numeric(ty) {
        write_decimal(value, out)?;
        Ok(IsNull::No)
    } else if <f64 as ToSql>::accepts(ty) {
        value.to_f64().unwrap_or(f64::NAN).to_sql(ty, out)
    } else {
        value.to_string().to_sql(ty, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numeric_raw(weight: i16, sign: u16, scale: i16, digits: &[i16]) -> BytesMut {
        let mut out = BytesMut::new();
        out.put_i16(digits.len() as i16);
        out.put_i16(weight);
        out.put_u16(sign);
        out.put_i16(scale);
        for digit in digits {
            out.put_i16(*digit);
        }
        out
    }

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
        let wrapper = ParamValueWrapper(ParamValue::String("gaussdb".to_string()));
        let mut out = BytesMut::new();
        wrapper.to_sql(&Type::TEXT, &mut out).unwrap();
        assert_eq!(out.as_ref(), b"gaussdb");
    }

    #[test]
    fn decimal_param_round_trips_numeric_binary() {
        for text in ["0", "1", "-1", "12345.6789", "-0.0012", "0.000001"] {
            let value = Decimal::from_str_exact(text).unwrap();
            let wrapper = ParamValueWrapper(ParamValue::Decimal(value));
            let mut out = BytesMut::new();
            assert!(matches!(
                wrapper.to_sql(&Type::NUMERIC, &mut out).unwrap(),
                IsNull::No
            ));
            let decoded = ParamValueWrapper::from_sql(&Type::NUMERIC, &out).unwrap();
            match decoded.0 {
                ParamValue::Decimal(d) => assert_eq!(d, value, "failed for {text}"),
                other => panic!("expected Decimal, got {:?}", other),
            }
        }
    }

    #[test]
    fn decimal_from_wire_format() {
        let raw = numeric_raw(0, SIGN_POS, 2, &[123, 4500]);
        let decoded = ParamValueWrapper::from_sql(&Type::NUMERIC, &raw).unwrap();
        match decoded.0 {
            ParamValue::Decimal(d) => assert_eq!(d.to_string(), "123.45"),
            other => panic!("expected Decimal, got {:?}", other),
        }
    }

    #[test]
    fn null_column_is_decoded_as_null() {
        let decoded = ParamValueWrapper::from_sql_null(&Type::TEXT).unwrap();
        assert!(matches!(decoded.0, ParamValue::Null));
    }
}
