use crate::base::entity::{Entity};

use crate::base::error::DatabaseError;
use crate::base::param::ParamValue;

use tracing::{error, warn};
use std::option::Option;
use std::sync::{Arc};
use tokio::sync::Mutex;
use crate::base::mapping::Mapping;

pub trait RowType{
    fn col_to_v_by_index(&self, col_index: usize, ) -> Result<ParamValue, DatabaseError> where Self: Sized ;

    fn col_to_v_by_name(&self, col_name: &str) -> Result<ParamValue, DatabaseError> where Self: Sized ;
}

/// 方言占位符风格。
///
/// core 的 sql_generator 统一产出 `?` 占位符；各方言执行器只需声明自己的原生占位符风格，
/// `exec_basic` / `query_basic` 会在下发 SQL 前统一完成翻译——
/// 新增方言时**不再需要**把 `replacen` 循环手抄进自己的 `query` / `execute`（§27 建议 2 收口）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceholderStyle {
    /// `?` 原生占位（MySQL / SQLite / 达梦 等），无需翻译。
    QMark,
    /// Oracle 顺序绑定 `:1, :2, …`。
    OraclePositional,
    /// PostgreSQL 序号绑定 `$1, $2, …`。
    PostgresDollar,
}

impl PlaceholderStyle {
    /// 按绑定参数个数把 core 统一产出的 `?` 翻成方言原生占位符。
    ///
    /// 语义与既有各方言 executor 内联循环完全一致：按顺序替换前 N 个 `?`，
    /// 无参 SQL 循环 0 次原样返回（DDL / 无参查询零影响）。
    pub fn translate(&self, sql: &str, param_count: usize) -> String {
        match self {
            PlaceholderStyle::QMark => sql.to_string(),
            PlaceholderStyle::OraclePositional | PlaceholderStyle::PostgresDollar => {
                let mut sql = sql.to_string();
                for i in 0..param_count {
                    let ph = match self {
                        PlaceholderStyle::OraclePositional => format!(":{}", i + 1),
                        _ => format!("${}", i + 1),
                    };
                    sql = sql.replacen("?", &ph, 1);
                }
                sql
            }
        }
    }
}

#[allow(async_fn_in_trait)]
pub trait Executor{
    type Row<'a>: RowType + 'a;
    type Conn;

    /// 本方言的原生占位符风格，默认 `?` 原生（不翻译）。
    /// 需要翻译的方言（Oracle / PostgreSQL 等）覆写本方法即可，
    /// 翻译统一发生在 `exec_basic` / `query_basic` 下发 SQL 之前。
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
        F: for<'a> Fn(&Self::Row<'a>) -> Result<T, DatabaseError> + Send + Sync + 'static,
        Q: FnOnce(Vec<T>) -> Result<R, DatabaseError> + Send + 'static;
    async fn execute(
        &self,
        conn: Arc<Mutex<Self::Conn>>,
        sql: &str,
        params: &Vec<ParamValue>,
    ) -> Result<u64, DatabaseError>;


    async fn exec_basic(&self, sql: &str, params: &Vec<ParamValue>) -> Result<u64, DatabaseError> {
        warn!("execute sql: {} with params: {:?}", sql, params);
        // 占位符翻译统一收口在 core（§27 建议 2）：按方言风格把 `?` 翻成原生占位符后再下发
        let sql = self.placeholder_style().translate(sql, params.len());
        let conn_ref = self.get_conn_ref();
        if conn_ref.is_ok() {
            let conn_ref = conn_ref?.clone();
            self.execute(conn_ref, &sql, params).await
        } else {
            let conn: Self::Conn = self.get_conn().await?;
            self.execute(Arc::new(Mutex::new(conn)), &sql, params).await
        }
    }


    async fn query_basic<T, R, F, Q>(
        &self,
        sql: &str,
        params: &Vec<ParamValue>,
        mapper: F,
        processor: Q,
    ) -> Result<R, DatabaseError>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: for<'a> Fn(&Self::Row<'a>) -> Result<T, DatabaseError> + Send + 'static + Sync,
        Q: FnOnce(Vec<T>) -> Result<R, DatabaseError> + Send + 'static{

        warn!("query sql: {} with params: {:?}", sql, params);
        // 占位符翻译统一收口在 core（§27 建议 2）：按方言风格把 `?` 翻成原生占位符后再下发
        let sql = self.placeholder_style().translate(sql, params.len());
        let conn_ref = self.get_conn_ref();
        if conn_ref.is_ok() {
            let conn_ref = conn_ref?.clone();
            self.query(conn_ref, &sql, params, mapper, processor).await // 现在可以借用
        } else {
            let conn = self.get_conn().await?;
            self.query(Arc::new(Mutex::new(conn)), &sql, params, mapper, processor).await
        }
    }

    fn row_to_e<E>(row: &Self::Row<'_>) -> Result<E, DatabaseError> where E:Mapping{
        let mut e = E::new();
        for col in E::column_names() {
            let val = row.col_to_v_by_name(col)?;
            e.set_value_by_column_name(col, val);
        }
        Ok(e)
    }

    fn get_conn_ref(&self)-> Result<Arc<Mutex<Self::Conn>>,DatabaseError> ;

    async fn get_conn(&self)-> Result<Self::Conn,DatabaseError>;

    async fn query_some<E>(&self, sql:&str, params: &Vec<ParamValue>) -> Result<Vec<E>,DatabaseError> where E:Mapping{
        self.query_basic::<E, Vec<E>, _, _>(sql, params, |row|Self::row_to_e(row), |results: Vec<E>| {
            Ok(results)
        }).await
    }

    // 查询单个结果
    async fn query_one<E>(&self, sql:&str, params: &Vec<ParamValue>) -> Result<Option<E>,DatabaseError> where E:Mapping{
        {
            self.query_basic::<E, Option<E>, _, _>(sql, params, |row|Self::row_to_e(row), |results: Vec<E>| {
                Ok(results.into_iter().next())
            }).await
        }
    }

    async fn query_one_value<T>(&self, sql:&str, params: &Vec<ParamValue>) -> Result<Option<T>,DatabaseError> where Option<T>:From<ParamValue>+Send+Sync+'static{
        self.query_basic::<_, _, _, _>(
            sql,
            params,
            |row| {
                    let v = (row).col_to_v_by_index(0).unwrap();
                    Ok(v)
                },
            |results: Vec<ParamValue>| {
                if results.is_empty() {
                    return Ok(None)
                }
                Ok(results[0].clone().into())
            },
        ).await
    }

    async fn query_count(&self, sql:&str, params: &Vec<ParamValue>) -> Result<u64,DatabaseError>{
        self.query_basic::<i64, u64, _, _>(
            sql,
            params,
            |row| {
                let v = (row).col_to_v_by_index(0).unwrap();
                Ok(v.into())
            },
            |results: Vec<i64>| Ok(results[0] as u64),
        ).await
    }
    // 执行插入操作，返回主键
    async fn insert<E>(&self, sql:&str, params: &Vec<ParamValue>) -> Result<Option<E::K>,DatabaseError>where E:Entity{
        self.query_basic::<ParamValue, Option<E::K>, _, _>(
            sql,
            params,
            |row| {
                let val = (row).col_to_v_by_index(0);
                return match val {
                    Ok(v) => Ok(v),
                    Err(e) => {
                        error!("Error: {}", e);
                        Ok(ParamValue::Null)
                    },
                }
            },
            |results: Vec<ParamValue>| {
                if results.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(results[0].clone().into()))
                }
            },
        ).await
    }

     async fn insert_batch<E>(&self, sql: &str, params: &Vec<ParamValue>) -> Result<u64, DatabaseError>
    where
        E: Entity,
    {
        self.exec_basic(sql, params).await
    }

    async fn delete(&self, sql: &str, params: &Vec<ParamValue>) -> Result<u64, DatabaseError> {
        self.exec_basic(sql, params).await
    }

    async fn update(&self, sql: &str, params: &Vec<ParamValue>) -> Result<u64, DatabaseError> {
        self.exec_basic(sql, params).await
    }

    async fn execute_sql(&self, sql: &str, params: &Vec<ParamValue>) -> Result<u64, DatabaseError> {
        self.exec_basic(sql, params).await
    }

    async fn start_transaction(&self)->Result<(),DatabaseError>{
        Err(DatabaseError::NotSupportedError("start_transaction".to_string()))
    }
    async fn commit(&self)->Result<(),DatabaseError>{
        Err(DatabaseError::NotSupportedError("commit".to_string()))
    }
    async fn rollback(&self)->Result<(),DatabaseError>{
        Err(DatabaseError::NotSupportedError("rollback".to_string()))
    }
    
    async fn transaction_basic_exec<F, T, Fut>(&self,func: F) -> Result<T, DatabaseError>
    where
        F: FnOnce() -> Fut ,  // BF 返回 Future
        Fut: Future<Output = Result<T, DatabaseError>>;
}

#[macro_export]
macro_rules! with_conn_scope {
    // 指定注册器、self、func
    ($register:expr, $self:expr, $func:expr) => {{
        use std::sync::Arc;
        use tokio::sync::Mutex;
        
        let conn = $self.get_conn().await?;
        $register.scope(Arc::new(Mutex::new(conn)), async {{
            $func().await
        }}).await
    }};
}

#[cfg(test)]
mod placeholder_tests {
    use super::*;

    #[test]
    fn qmark_style_is_noop() {
        let sql = "insert into t(a,b) values (?,?)";
        assert_eq!(
            PlaceholderStyle::QMark.translate(sql, 2),
            sql,
            "`?` 原生方言必须原样返回"
        );
    }

    #[test]
    fn zero_params_leaves_sql_unchanged() {
        let sql = "select 1 from dual";
        for style in [
            PlaceholderStyle::QMark,
            PlaceholderStyle::OraclePositional,
            PlaceholderStyle::PostgresDollar,
        ] {
            assert_eq!(
                style.translate(sql, 0),
                sql,
                "无参 SQL 循环 0 次必须原样返回（DDL/无参查询零影响）"
            );
        }
    }

    #[test]
    fn oracle_positional_replaces_in_order() {
        assert_eq!(
            PlaceholderStyle::OraclePositional
                .translate("select * from t where a = ? and b like ?", 2),
            "select * from t where a = :1 and b like :2",
            "按顺序替换为 :1 :2，与绑定参数同序"
        );
    }

    #[test]
    fn postgres_dollar_replaces_in_order() {
        assert_eq!(
            PlaceholderStyle::PostgresDollar
                .translate("insert into t(a,b) values (?,?)", 2),
            "insert into t(a,b) values ($1,$2)"
        );
    }

    #[test]
    fn fewer_params_than_marks_leaves_rest_untouched() {
        // 与既有口径一致：只替换前 N 个 `?`
        assert_eq!(
            PlaceholderStyle::OraclePositional.translate("a = ? and b = ? and c = ?", 1),
            "a = :1 and b = ? and c = ?"
        );
    }
}
