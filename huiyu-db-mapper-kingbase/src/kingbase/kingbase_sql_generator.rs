use huiyu_db_mapper_core::base::entity::Entity;
use huiyu_db_mapper_core::base::param::ParamValue;
use huiyu_db_mapper_core::sql::sql_generator::{
    BaseSqlGenerator, PageSqlGenerator, QueryWrapperSqlGenerator, WhereSqlGenerator,
};

pub const KINGBASE_SQL_GENERATOR: KingbaseSqlGenerator = KingbaseSqlGenerator {};
pub struct KingbaseSqlGenerator;

impl PageSqlGenerator for KingbaseSqlGenerator {
    fn gen_page_query_sql(
        &self,
        query_sql: &str,
        current_page: u64,
        page_size: u64,
    ) -> (String, u64, u64) {
        (
            format!("select * from({}) limit ? offset ?", query_sql),
            page_size,
            (current_page - 1) * page_size,
        )
    }
}

impl WhereSqlGenerator for KingbaseSqlGenerator {}

impl BaseSqlGenerator for KingbaseSqlGenerator {
    /// KingbaseES 的 PG 兼容模式与 Oracle 兼容模式均使用双引号转义大小写敏感标识符。
    fn gen_case_sensitive(&self, column: &str) -> String {
        format!("\"{}\"", column)
    }

    fn gen_insert_and_get_id_sql<E>(&self, e: &E) -> (String, Vec<ParamValue>)
    where
        E: Entity,
    {
        let (sql, params) = self.gen_insert_one_sql(e);
        (
            format!(
                "{} returning {}",
                sql,
                self.transfer_case_sensitive_name::<E>(E::key_name())
            ),
            params,
        )
    }
}

impl QueryWrapperSqlGenerator for KingbaseSqlGenerator {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sql_uses_limit_offset() {
        let (sql, size, offset) =
            KINGBASE_SQL_GENERATOR.gen_page_query_sql("select * from t", 3, 10);
        assert_eq!(sql, "select * from(select * from t) limit ? offset ?");
        assert_eq!(size, 10);
        assert_eq!(offset, 20);
    }

    #[test]
    fn case_sensitive_identifiers_use_double_quotes() {
        assert_eq!(
            KINGBASE_SQL_GENERATOR.gen_case_sensitive("UserName"),
            "\"UserName\""
        );
    }
}
