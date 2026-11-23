use crate::base::entity::{ColumnType, Entity};
use crate::base::error::DatabaseError;
use crate::base::page::Page;
use crate::base::param::ParamValue;
use chrono::Local;
use crate::query::query::{QueryItem, QueryItemGroup, SetItem};
use crate::query::query::QueryItemNode::{Item, ItemGroup};
use crate::query::query_wrapper::QueryWrapper;

pub trait WhereSqlGenerator{
    fn eq(&self, column:&str)->String{
        format!("{} = ?", column)
    }
    fn ne(&self, column:&str)->String{
        format!("{} != ?", column)
    }
    fn lt(&self, column:&str)->String{
        format!("{} < ?", column)
    }
    fn le(&self, column:&str)->String{
        format!("{} <= ?", column)
    }
    fn gt(&self, column:&str)->String{
        format!("{} > ?", column)
    }
    fn ge(&self, column:&str)->String{
        format!("{} >= ?", column)
    }
    fn between(&self, column:&str)->String{
        format!("{} between ? and ?", column)
    }
    fn like(&self, column:&str)->String{
        format!("{} like ?", column)
    }
    fn not_like(&self, column:&str)->String{
        format!("{} != ?", column)
    }
    fn is_null(&self, column:&str)->String{
        format!("{} is null", column)
    }
    fn is_not_null(&self, column:&str)->String{
        format!("{} is not null", column)
    }
    fn in_vec(&self, column:&str, vec_size: usize)->String{
        format!("{} in ({})", column,vec!["?";vec_size].join(","))
    }
    fn in_sql(&self, column:&str, sql: &str)->String{
        format!("{} in ({})", column,sql)
    }
    fn not_in_vec(&self, column:&str, vec_size: usize)->String{
        format!("{} not in ({})", column,vec!["?";vec_size].join(","))
    }
    fn not_in_sql(&self, column:&str, sql: &str)->String{
        format!("{} not in ({})", column,sql)
    }

    fn apply_sql(&self, sql: &str, _: usize)->String{
        sql.to_string()
    }
    
    fn exist(&self, sql:&str)->String{
        format!("exists ({})", sql)
    }
    
    fn not_exist(&self, sql:&str)->String{
        format!("not exists ({})", sql)
    }
}

pub trait PageSqlGenerator{
    fn gen_page_query_sql(&self, query_sql:&str, current_page: u64, page_size: u64)->(String,u64,u64);
    fn gen_page_total_sql(&self, query_sql:&str)->String{
        format!("select count(*) from ({}) t", query_sql)
    }
}

pub trait BaseSqlGenerator{
    fn transfer_case_sensitive_name<E>(&self, value: &str) ->String where E:Entity{  
        if E::is_case_sensitive(){
            return self.gen_case_sensitive(value);
        }
        value.to_string()
    }

    fn gen_case_sensitive(&self, column:&str)->String{
        column.to_string()
    }
    fn gen_insert_one_sql<E>(&self, e: &E) ->(String, Vec<ParamValue>) where E:Entity{
        let mut params = Vec::new();
        let mut column_names = Vec::new();
        for column_info in E::get_column_infos(){
            let value = e.get_value_by_column_name(column_info.column_name);
            if value.is_not_null(){
                column_names.push(self.transfer_case_sensitive_name::<E>(column_info.column_name));
                params.push(value);
            }else if column_info.column_type==ColumnType::DateTime && (column_info.fill_on_insert || column_info.fill_on_update){
                    column_names.push(self.transfer_case_sensitive_name::<E>(column_info.column_name));
                    params.push(ParamValue::DateTime(Local::now()));

            }
        }
        (format!("insert into {}({}) values ({})", self.transfer_case_sensitive_name::<E>(E::table_name()),column_names.join(","),vec!["?";column_names.len()].join(",")),params)
    }

    fn gen_insert_batch_sql<E>(&self, e_vec: &Vec<E>)->(String,Vec<ParamValue>) where E:Entity{
        // 列名与绑定参数同取一份 get_column_infos()：数量/顺序天然一致，占位符个数恒等于参数个数，
        // 从根上杜绝「全列占位 vs 非空绑定」错位（缺陷一的真正来源）；单用 column_names() 时二者可能不同源。
        let column_infos = E::get_column_infos();
        // 列名一律走 transfer_case_sensitive_name，与 gen_insert_one_sql / 查询侧同口径：
        // 大小写敏感库（如 MySQL 加反引号）下批量插入的列名不再漏转义。
        let column_names: Vec<String> = column_infos
            .iter()
            .map(|c| self.transfer_case_sensitive_name::<E>(c.column_name))
            .collect();
        let mut params = Vec::new();
        for e in e_vec{
            for column_info in &column_infos{
                let value = e.get_value_by_column_name(column_info.column_name);
                if value.is_not_null(){
                    params.push(value);
                }else if column_info.column_type==ColumnType::DateTime && (column_info.fill_on_insert || column_info.fill_on_update){
                    params.push(ParamValue::DateTime(Local::now()));
                }else{
                    // 列名与占位符按全列生成，空列也必须占一个位：
                    // 少绑一个参数会在服务端解析期就撞「Statement takes 15 parameters but 14 was supplied」
                    params.push(ParamValue::Null);
                }
            }
        }
        // 多行元组之间只能是逗号：写成空格 MySQL 解析期即报 1064，整批一行不剩
        // （N=1 时 join 不产生分隔符，所以这条分支只在批量第一次长到两行那天才暴露）
        let row_ph = format!("({})", vec!["?";column_names.len()].join(","));
        (format!("insert into {}({}) values {}", self.transfer_case_sensitive_name::<E>(E::table_name()),column_names.join(","),vec![row_ph.as_str();e_vec.len()].join(",")),params)
    }

    fn gen_select_by_key_sql<E>(&self,k : E::K) ->(String,ParamValue) where E:Entity{
        let case_names = E::column_names().iter().map(|name| self.transfer_case_sensitive_name::<E>(name)).collect::<Vec<String>>().join(",");
        (format!("select {} from {} where {} = ?", case_names,self.transfer_case_sensitive_name::<E>(E::table_name()),self.transfer_case_sensitive_name::<E>(E::key_name())),k.into())
    }

    fn gen_select_by_keys_sql<E>(&self,ks : Vec<E::K>) ->(String,Vec<ParamValue>) where E:Entity{
        let case_names = E::column_names().iter().map(|name| self.transfer_case_sensitive_name::<E>(name)).collect::<Vec<String>>().join(",");
        (format!("select {} from {} where {} = ?", case_names, self.transfer_case_sensitive_name::<E>(E::table_name()),self.transfer_case_sensitive_name::<E>(E::key_name())),ks.into_iter().map(|k| k.into()).collect::<Vec<ParamValue>>())
    }

    fn gen_delete_by_key_sql<E>(&self,k : &E::K) ->(String,ParamValue) where E:Entity{
        (format!("delete from {} where {} = ?", self.transfer_case_sensitive_name::<E>(E::table_name()),self.transfer_case_sensitive_name::<E>(E::key_name())),k.clone().into())
    }

    fn gen_delete_by_keys_sql<E>(&self,ks : &Vec<E::K>) ->(String,Vec<ParamValue>) where E:Entity{
        (format!("delete from {} where {} in ({})", self.transfer_case_sensitive_name::<E>(E::table_name()),self.transfer_case_sensitive_name::<E>(E::key_name()),vec!["?";ks.len()].join(",")),ks.into_iter().map(|k| k.clone().into()).collect::<Vec<ParamValue>>())
    }

    fn gen_update_by_key_sql<E>(&self,e: &E) ->(String,Vec<ParamValue>) where E:Entity{
        let mut params = Vec::new();
        let mut update_sql_parts = Vec::new();
        for column_info in E::get_column_infos(){
            if column_info.is_primary_key {
                continue;
            }
            // M58 建议1：反查用逻辑名（原始列名），下发用物理名（转义列名）——
            // Mapping::get_value_by_column_name 的 match 臂由宏按原始列名生成，传转义串
            // 会落 _ => Null，大小写敏感实体的 update 路径恒读到 NULL。
            let value = e.get_value_by_column_name(column_info.column_name);
            if column_info.update_null || value.is_not_null(){
                update_sql_parts.push(format!("{} = ?", self.transfer_case_sensitive_name::<E>(column_info.column_name)));
                params.push(value);
            }else if column_info.fill_on_update && column_info.column_type==ColumnType::DateTime{
                update_sql_parts.push(format!("{} = ?", self.transfer_case_sensitive_name::<E>(column_info.column_name)));
                params.push(ParamValue::DateTime(Local::now()));
            }
        }
        params.push(e.key().into());
        (format!("update {} set {} where {} = ?", self.transfer_case_sensitive_name::<E>(E::table_name()),update_sql_parts.join(","),self.transfer_case_sensitive_name::<E>(E::key_name())) ,params)
    }

    fn gen_insert_and_get_id_sql<E>(&self, e: &E) ->(String,Vec<ParamValue>) where E:Entity;
}

pub trait QueryWrapperSqlGenerator : BaseSqlGenerator + PageSqlGenerator + WhereSqlGenerator {
    /// 生成 `update $table set ... where ...`
    ///
    /// SET 侧由两段拼成，顺序固定：先实体侧、后调用侧点名列。
    /// - `is_update_null = false`（即 `update`）：只有非 None 列（或列上挂了 `update_null`）进 SET，
    ///   `None` 的语义是「这一列我不提」，所以这条路**写不出 NULL**；
    /// - `is_update_null = true`（即 `update_with_null`）：实体**全部列**进 SET，`None` 直接写成 NULL，
    ///   且**主键也在 SET 里**（本路径不跳过 `is_primary_key`）⇒ 调用方得先读整行、自己守住主键；
    /// - `query_wrapper` 的 `set` / `set_null`：本次调用点名的列一律追加进 SET；与实体侧同列时
    ///   以点名为准（实体侧让位），避免拼出 `set a = ?, a = ?`——PostgreSQL 会当场拒绝同列多次赋值。
    ///
    /// 两个面返回 `Err` 而不是 panic / 非法 SQL：
    /// - where 为空：旧实现在此 `.unwrap()` 直接panic，一次漏写条件就能把调用方工作线程打挂；
    ///   也不能退化成无 where 的全表更新，框架层直接拒；
    /// - SET 一列都没有：拼出来就是 `update t set  where ...` 非法 SQL，同样在生成期拦下。
    fn gen_update_sql<E>(&self, e: &E, query_wrapper: &QueryWrapper<E>, is_update_null: bool) -> Result<(String, Vec<ParamValue>), DatabaseError>
    where
        E: Entity
    {
        let mut params = Vec::new();
        let mut update_sql_parts = Vec::new();
        // 调用侧点名的原始列名：实体侧遇到同名列让位，以点名值为准
        let named_columns: Vec<&str> = query_wrapper.query.set_items.iter().map(|item| item.column()).collect();
        for column_info in E::get_column_infos() {
            if named_columns.contains(&column_info.column_name) {
                continue;
            }
            // M58 建议1：反查用逻辑名（原始列名），下发用物理名（转义列名）
            let value = e.get_value_by_column_name(column_info.column_name);
            // let value = e.get_value_by_column_name(self.transfer_column_name::<E>(column_info.column_name));
            if is_update_null || column_info.update_null || value.is_not_null() {
                update_sql_parts.push(format!("{} = ?", self.transfer_case_sensitive_name::<E>(column_info.column_name)));
                params.push(value);
            } else if column_info.fill_on_update && column_info.column_type == ColumnType::DateTime {
                update_sql_parts.push(format!("{} = ?", self.transfer_case_sensitive_name::<E>(column_info.column_name)));
                params.push(ParamValue::DateTime(Local::now()));
            }
        }
        // 点名列与实体列走同一套大小写敏感转义口径，同一语句里不会一个转义一个不转义
        for set_item in &query_wrapper.query.set_items {
            let (column, value) = match set_item {
                SetItem::Set(column, value) => (*column, value.clone()),
                SetItem::SetNull(column) => (*column, ParamValue::Null),
            };
            update_sql_parts.push(format!("{} = ?", self.transfer_case_sensitive_name::<E>(column)));
            params.push(value);
        }
        if update_sql_parts.is_empty() {
            return Err(DatabaseError::CommonError(format!("update [{}] generates an empty SET: no column is not null and none is named by set/set_null", E::table_name())));
        }
        let (where_sql, param_types) = self.gen_where_sql(query_wrapper).ok_or_else(||
            DatabaseError::CommonError(format!("update [{}] with an empty where condition is rejected: it would rewrite every row of the table", E::table_name()))
        )?;
        params.extend(param_types);
        Ok((format!("update {} set {} where {}", self.transfer_case_sensitive_name::<E>(E::table_name()), update_sql_parts.join(","), where_sql), params))
    }

    /// 生成 `delete from $table where ...`；where 为空同样返回 `Err`（静默删全表比报错危险，旧实现此处 `.unwrap()` 会 panic）
    fn gen_delete_sql<E>(&self, query_wrapper: &QueryWrapper<E>) -> Result<(String, Vec<ParamValue>), DatabaseError>
    where
        E: Entity
    {
        let (where_sql, params) = self.gen_where_sql(query_wrapper).ok_or_else(||
            DatabaseError::CommonError(format!("delete from [{}] with an empty where condition is rejected: it would drop every row of the table", E::table_name()))
        )?;
        Ok((format!("delete from {} where {}", self.transfer_case_sensitive_name::<E>(E::table_name()), where_sql), params))
    }
    fn gen_query_column_sql<E>(&self, query_wrapper: &QueryWrapper<E>) -> String
    where
        E: Entity
    {
        if query_wrapper.query.select_include_columns.len() > 0 {
            return query_wrapper.query.select_include_columns.join(",");
        }
        let mut column_names: Vec<_> = E::column_names();
        if query_wrapper.query.select_exclude_columns.len() > 0 {
            column_names.retain(|c| !query_wrapper.query.select_exclude_columns.contains(c));
        }
        column_names.join(",")
    }


    fn gen_where_sql<E>(&self, query_wrapper: &QueryWrapper<E>) -> Option<(String, Vec<ParamValue>)>
    where
        E: Entity
    {
        if query_wrapper.query.is_empty() {
            return None
        }
        let (where_sql, param_type_vec) = self.query_group_to_sql::<>(&query_wrapper.query.query_group);
        Some((where_sql, param_type_vec))
    }

    fn gen_query_sql<E>(&self, query_wrapper: &QueryWrapper<E>) -> (String, Vec<ParamValue>)
    where
        E: Entity
    {
        let mut params = Vec::new();
        let query_column_sql = self.gen_query_column_sql(query_wrapper);
        let where_sql_opt = self.gen_where_sql(query_wrapper);
        let mut sql;
        if where_sql_opt.is_some() {
            let (where_sql, param_types) = where_sql_opt.unwrap();
            sql = format!("select {} from {} where {}", query_column_sql, self.transfer_case_sensitive_name::<E>(E::table_name()), where_sql);
            params.extend(param_types);
        } else {
            sql = format!("select {} from {}", query_column_sql, self.transfer_case_sensitive_name::<E>(E::table_name()));
        }
        if !query_wrapper.query.group_by_columns.is_empty() {
            sql.push_str(format!(" group by {}", query_wrapper.query.group_by_columns.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(",")).as_str());
        }
        if !query_wrapper.query.order_by_types.is_empty() {
            let mut order_sql = Vec::new();
            for (c, order_by) in query_wrapper.query.order_by_types.iter() {
                order_sql.push(format!("{} {}", c, match order_by {
                    true => "ASC",
                    false => "DESC"
                }));
            }
            sql.push_str(format!(" order by {}", order_sql.join(",")).as_str());
        }
        if query_wrapper.query.limit_size.is_some() {
            let p1;
            let p2;
            (sql, p1, p2) = self.gen_page_query_sql(&sql, 1u64, query_wrapper.query.limit_size.unwrap());
            params.push(ParamValue::U64(p1));
            params.push(ParamValue::U64(p2));
        }
        (sql, params)
    }
    fn gen_page_sql<E>(&self, page: &Page, query_wrapper: &QueryWrapper<E>) -> (String, String, Vec<ParamValue>)
    where
        E: Entity,
    {
        let (mut sql, mut params) = self.gen_query_sql(query_wrapper);
        let p1;
        let p2;
        let total_page_sql = self.gen_page_total_sql(&sql.as_str());
        (sql, p1, p2) = self.gen_page_query_sql(&sql.as_str(), page.current_page, page.page_size);
        params.push(ParamValue::U64(p1));
        params.push(ParamValue::U64(p2));
        (sql, total_page_sql, params)
    }

    fn query_group_to_sql(&self, query_item_group: &QueryItemGroup) -> (String, Vec<ParamValue>) {
        let mut query_value_vec = Vec::new();
        let mut where_sql_vec = Vec::new();
        for query_item_node in &query_item_group.query_item_nodes {
            match query_item_node {
                Item(query_item) => {
                    match query_item {
                        QueryItem::Eq(column, param_value) => {
                            where_sql_vec.push(self.eq(column));
                            query_value_vec.push(param_value.clone());
                        }
                        QueryItem::Ne(column, param_value) => {
                            where_sql_vec.push(self.ne(column));
                            query_value_vec.push(param_value.clone());
                        }
                        QueryItem::Lt(column, param_value) => {
                            where_sql_vec.push(self.lt(column));
                            query_value_vec.push(param_value.clone());
                        }
                        QueryItem::Le(column, param_value) => {
                            where_sql_vec.push(self.le(column));
                            query_value_vec.push(param_value.clone());
                        }
                        QueryItem::Gt(column, param_value) => {
                            where_sql_vec.push(self.gt(column));
                            query_value_vec.push(param_value.clone());
                        }
                        QueryItem::Ge(column, param_value) => {
                            where_sql_vec.push(self.ge(column));
                            query_value_vec.push(param_value.clone());
                        }
                        QueryItem::Between(column, param_value_start, param_value_end) => {
                            where_sql_vec.push(self.between(column));
                            query_value_vec.push(param_value_start.clone());
                            query_value_vec.push(param_value_end.clone());
                        }
                        QueryItem::Like(column, param_value) => {
                            where_sql_vec.push(self.like(column));
                            query_value_vec.push(ParamValue::String(format!("%{}%", param_value.to_string())));
                        }
                        QueryItem::LikeLeft(column, param_value) => {
                            where_sql_vec.push(self.like(column));
                            query_value_vec.push(ParamValue::String(format!("%{}", param_value.to_string())));
                        }
                        QueryItem::LikeRight(column, param_value) => {
                            where_sql_vec.push(self.like(column));
                            query_value_vec.push(ParamValue::String(format!("{}%", param_value.to_string())));
                        }
                        QueryItem::NotLike(column, param_value) => {
                            where_sql_vec.push(self.not_like(column));
                            query_value_vec.push(ParamValue::String(format!("%{}%", param_value.to_string())));
                        }
                        QueryItem::NotLikeLeft(column, param_value) => {
                            where_sql_vec.push(self.not_like(column));
                            query_value_vec.push(ParamValue::String(format!("%{}", param_value.to_string())));
                        }
                        QueryItem::NotLikeRight(column, param_value) => {
                            where_sql_vec.push(self.not_like(column));
                            query_value_vec.push(ParamValue::String(format!("{}%", param_value.to_string())));
                        }
                        QueryItem::IsNotNull(column) => {
                            where_sql_vec.push(self.is_not_null(column));
                        }
                        QueryItem::IsNull(column) => {
                            where_sql_vec.push(self.is_null(column));
                        }
                        QueryItem::In(column, param_values) => {
                            where_sql_vec.push(self.in_vec(column, param_values.len()));
                            query_value_vec.extend(param_values.to_vec());
                        }
                        QueryItem::NotIn(column, param_values) => {
                            where_sql_vec.push(self.not_in_vec(column, param_values.len()));
                            query_value_vec.extend(param_values.to_vec());
                        }
                        QueryItem::InSql(column, sql) => {
                            where_sql_vec.push(self.in_sql(column, sql));
                        }
                        QueryItem::NotInSql(column, sql) => {
                            where_sql_vec.push(self.not_in_sql(column, sql));
                        }
                        QueryItem::ApplySql(sql, param_values) => {
                            where_sql_vec.push(self.apply_sql(sql, param_values.len()));
                            query_value_vec.extend(param_values.to_vec());
                        }
                        QueryItem::ExistsSql(sql, param_values) => {
                            where_sql_vec.push(self.exist(sql));
                            query_value_vec.extend(param_values.to_vec());
                        }
                        QueryItem::NotExistsSql(sql, param_values) => {
                            where_sql_vec.push(self.not_exist(sql));
                            query_value_vec.extend(param_values.to_vec());
                        }
                    }
                }
                ItemGroup(query_item_group) => {
                    let (sub_sql, sub_param_vec) = self.query_group_to_sql(query_item_group);
                    where_sql_vec.push(format!("({})", sub_sql));
                    query_value_vec.extend(sub_param_vec);
                }
            }
        }
        (where_sql_vec.join(format!(" {} ", query_item_group.relation_type.to_sql()).as_str()), query_value_vec)
    }
}

#[cfg(test)]
mod tests {
    use super::{BaseSqlGenerator, PageSqlGenerator, QueryWrapperSqlGenerator, WhereSqlGenerator};
    use crate::base::entity::{ColumnInfo, ColumnType, Entity, FieldType, KeyGenerateType};
    use crate::base::mapping::Mapping;
    use crate::base::param::ParamValue;
    use crate::query::query_wrapper::QueryWrapper;
    use chrono::{DateTime, Local};

    /// 生成器桩件：用例只走 `BaseSqlGenerator` 的默认实现，自增主键分支不需要
    struct Gen;

    impl BaseSqlGenerator for Gen {
        fn gen_insert_and_get_id_sql<E>(&self, _: &E) -> (String, Vec<ParamValue>)
        where
            E: Entity,
        {
            unreachable!("批量插入用例不经过自增主键分支")
        }
    }

    impl WhereSqlGenerator for Gen {}

    impl PageSqlGenerator for Gen {
        fn gen_page_query_sql(&self, query_sql: &str, current_page: u64, page_size: u64) -> (String, u64, u64) {
            (format!("{} limit ?, ?", query_sql), (current_page - 1) * page_size, page_size)
        }
    }

    impl QueryWrapperSqlGenerator for Gen {}

    /// 大小写敏感生成器：`gen_case_sensitive` 加反引号，模拟 MySQL 口径
    struct QuoteGen;

    impl BaseSqlGenerator for QuoteGen {
        fn gen_case_sensitive(&self, column: &str) -> String {
            format!("`{}`", column)
        }

        fn gen_insert_and_get_id_sql<E>(&self, _: &E) -> (String, Vec<ParamValue>)
        where
            E: Entity,
        {
            unreachable!("批量插入用例不经过自增主键分支")
        }
    }

    impl WhereSqlGenerator for QuoteGen {}

    impl PageSqlGenerator for QuoteGen {
        fn gen_page_query_sql(&self, query_sql: &str, current_page: u64, page_size: u64) -> (String, u64, u64) {
            (format!("{} limit ?, ?", query_sql), (current_page - 1) * page_size, page_size)
        }
    }

    impl QueryWrapperSqlGenerator for QuoteGen {}

    /// 三列最小实体（id / name / create_time）。`time_fill` 只能编进类型里：
    /// `get_column_infos()` 是关联函数，读不到实例字段。
    macro_rules! batch_entity {
        ($name:ident, $time_fill:expr, $case_sensitive:expr) => {
            struct $name {
                id: Option<i64>,
                name: Option<String>,
                create_time: Option<DateTime<Local>>,
            }

            impl $name {
                fn of(id: i64, name: Option<&str>) -> Self {
                    Self {
                        id: Some(id),
                        name: name.map(str::to_string),
                        create_time: None,
                    }
                }
            }

            impl Mapping for $name {
                fn column_names() -> Vec<&'static str> {
                    vec!["id", "name", "create_time"]
                }

                fn field_names() -> Vec<&'static str> {
                    vec!["id", "name", "create_time"]
                }

                fn new() -> Self {
                    Self { id: None, name: None, create_time: None }
                }

                fn get_value_by_field_name(&self, field_name: &str) -> ParamValue {
                    self.get_value_by_column_name(field_name)
                }

                fn get_value_by_column_name(&self, column_name: &str) -> ParamValue {
                    match column_name {
                        "id" => self.id.map(ParamValue::from).unwrap_or(ParamValue::Null),
                        "name" => self.name.clone().map(ParamValue::from).unwrap_or(ParamValue::Null),
                        "create_time" => self.create_time.clone().map(ParamValue::from).unwrap_or(ParamValue::Null),
                        // M58：宏生成的实现按原始列名匹配；若传入转义列名（`name` / "name" 等）
                        // 则落此分支。修复取值口径后正常流程不会命中这里，命中即说明有调用点仍传转义串。
                        _ => {
                            debug_assert!(
                                false,
                                "stub: unrecognized column name \"{column_name}\" — should be the logical (original) name"
                            );
                            ParamValue::Null
                        }
                    }
                }

                fn set_value_by_field_name(&mut self, _: &str, _: ParamValue) {
                    unreachable!("SQL 生成侧只读值")
                }

                fn set_value_by_column_name(&mut self, _: &str, _: ParamValue) {
                    unreachable!("SQL 生成侧只读值")
                }
            }

            impl Entity for $name {
                type K = i64;

                fn is_case_sensitive() -> bool {
                    $case_sensitive
                }

                fn key(&self) -> Self::K {
                    self.id.unwrap_or_default()
                }

                fn key_name() -> &'static str {
                    "id"
                }

                fn key_info() -> Option<ColumnInfo> {
                    Some(ColumnInfo::new(
                        "id",
                        FieldType::I64,
                        "id",
                        ColumnType::BigInt,
                        false,
                        false,
                        true,
                        false,
                        false,
                        KeyGenerateType::None,
                    ))
                }

                fn table_name() -> &'static str {
                    "t_batch_row"
                }

                fn get_column_infos() -> Vec<ColumnInfo> {
                    vec![
                        ColumnInfo::new("id", FieldType::I64, "id", ColumnType::BigInt, false, false, true, false, false, KeyGenerateType::None),
                        ColumnInfo::new("name", FieldType::String, "name", ColumnType::Varchar, false, false, false, false, false, KeyGenerateType::None),
                        ColumnInfo::new("create_time", FieldType::DateTime, "create_time", ColumnType::DateTime, false, $time_fill, false, false, false, KeyGenerateType::None),
                    ]
                }
            }
        };
    }

    batch_entity!(PlainRow, false, false); // create_time 不自动填充 ⇒ 空列必须绑 NULL
    batch_entity!(FilledRow, true, false); // create_time 走 fill_on_insert ⇒ 空值补当前时间
    batch_entity!(CaseRow, false, true);   // is_case_sensitive = true ⇒ 列名需按库口径转义

    /// 建议 1：按**调用**粒度点名清列 —— 稀疏实体 + `set_null` 就能写出 NULL，不必读整行
    #[test]
    fn update_set_null_writes_null_for_only_the_named_column() {
        let row = PlainRow::new(); // 全 None：实体侧一列都不提
        let qw = QueryWrapper::<PlainRow>::new().eq("id", 7i64).set_null("name");
        let (sql, params) = Gen.gen_update_sql(&row, &qw, false).unwrap();
        assert_eq!(sql, "update t_batch_row set name = ? where id = ?");
        assert!(matches!(params[0], ParamValue::Null), "点名列必须真绑 NULL");
        assert_eq!(sql.matches('?').count(), params.len(), "占位符个数必须与绑定参数个数相等");
    }

    /// 建议 1：点名列与实体同列时**以点名为准**，不能拼出 `set name = ?, name = ?`
    /// （PostgreSQL 对同列多次赋值直接报错，MySQL 则是后值覆盖前值，语义不可交叉）
    #[test]
    fn update_named_column_overrides_the_entity_side_assignment() {
        let row = PlainRow::of(3, Some("keep"));
        let qw = QueryWrapper::<PlainRow>::new().eq("id", 3i64).set_null("name");
        let (sql, params) = Gen.gen_update_sql(&row, &qw, false).unwrap();
        assert_eq!(sql.matches("name = ?").count(), 1, "同一列只能进 SET 一次");
        assert_eq!(sql, "update t_batch_row set id = ?,name = ? where id = ?");
        assert!(matches!(params[1], ParamValue::Null), "实体侧的 \"keep\" 应被点名值覆盖");
    }

    /// 建议 1：`set` 点名一个非 NULL 值，同样只让点名的那一列进 SET
    #[test]
    fn update_set_names_a_column_with_an_explicit_value() {
        let row = PlainRow::new();
        let qw = QueryWrapper::<PlainRow>::new().eq("id", 1i64).set("name", "named");
        let (sql, params) = Gen.gen_update_sql(&row, &qw, false).unwrap();
        assert_eq!(sql, "update t_batch_row set name = ? where id = ?");
        assert!(matches!(&params[0], ParamValue::String(v) if v.as_str() == "named"));
    }

    /// 建议 1（零回归护栏）：不用 `set`/`set_null` 时，SET 侧与改造前逐位一致；
    /// 点名也不参与 where 是否为空的判定（只点名不写条件依然被拒）
    #[test]
    fn update_without_named_columns_keeps_legacy_set_and_set_alone_is_not_a_where() {
        let row = PlainRow::of(5, Some("a"));
        let qw = QueryWrapper::<PlainRow>::new().eq("id", 5i64).le("create_time", 9i64);
        let (sql, params) = Gen.gen_update_sql(&row, &qw, false).unwrap();
        assert_eq!(sql, "update t_batch_row set id = ?,name = ? where id = ?  AND  create_time <= ?");
        assert_eq!(sql.matches('?').count(), params.len());

        let only_set = QueryWrapper::<PlainRow>::new().set_null("name");
        assert!(Gen.gen_update_sql(&row, &only_set, false).is_err(), "只点名不设 where 等于全表更新，必须拒");
    }

    /// 建议 1：点名列走与实体列同一套大小写敏感转义口径，不会一半转义一半不转义
    #[test]
    fn update_named_column_is_quoted_like_entity_columns() {
        let row = CaseRow::new();
        let qw = QueryWrapper::<CaseRow>::new().eq("id", 1i64).set_null("name");
        let (sql, params) = QuoteGen.gen_update_sql(&row, &qw, false).unwrap();
        assert_eq!(sql, "update `t_batch_row` set `name` = ? where id = ?");
        assert!(matches!(params[0], ParamValue::Null));
    }

    /// 建议 3（钉住 `update_with_null` 的三条语义，文档注释必须与之一致）：
    /// 全列进 SET、主键也在 SET、空值绑 NULL
    #[test]
    fn update_with_null_writes_every_column_including_primary_key() {
        let row = PlainRow::of(1, None);
        let qw = QueryWrapper::<PlainRow>::new().eq("id", 1i64);
        let (sql, params) = Gen.gen_update_sql(&row, &qw, true).unwrap();
        assert_eq!(sql, "update t_batch_row set id = ?,name = ?,create_time = ? where id = ?");
        assert!(matches!(params[0], ParamValue::I64(1)), "主键也进了 SET，调用方必须自己守住非空");
        assert!(matches!(params[1], ParamValue::Null), "未填的列被直接写成 NULL");
        assert!(matches!(params[2], ParamValue::Null));
    }

    /// 建议 4：空 wrapper 返回 `Err` 而不是 panic（旧实现两处 `.unwrap()` 均已实测报过 panic），
    /// SET 一列都没有的非法 SQL 也在生成期拦下
    #[test]
    fn update_and_delete_reject_empty_wrapper_instead_of_panicking() {
        let row = PlainRow::of(1, Some("a"));
        let empty = QueryWrapper::<PlainRow>::new();
        let upd = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Gen.gen_update_sql(&row, &empty, true)
        }));
        assert!(!upd.is_err(), "生成期不得再 panic");
        assert!(upd.ok().unwrap().is_err(), "空 wrapper 的 update 必须 Err，不能静默变成全表更新");

        let del = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Gen.gen_delete_sql::<PlainRow>(&empty)
        }));
        assert!(!del.is_err(), "生成期不得再 panic");
        assert!(del.ok().unwrap().is_err(), "空 wrapper 的 delete 必须 Err，不能静默变成全表删除");

        // 实体全 None、又没点名列 ⇒ `update t set  where ...` 是非法 SQL，旧实现会原样发进库
        let empty_set = QueryWrapper::<PlainRow>::new().eq("id", 1i64);
        assert!(Gen.gen_update_sql(&PlainRow::new(), &empty_set, false).is_err(), "SET 为空必须在生成期拦下");
    }

    /// 缺陷一：多行元组之间必须是逗号（旧实现用空格，MySQL 解析期直接 1064，整批一行不剩）
    #[test]
    fn insert_batch_separates_tuples_with_comma() {
        let rows = vec![PlainRow::of(1, Some("a")), PlainRow::of(2, Some("b"))];
        let (sql, params) = Gen.gen_insert_batch_sql(&rows);
        assert_eq!(sql, "insert into t_batch_row(id,name,create_time) values (?,?,?),(?,?,?)");
        assert!(!sql.contains(") ("), "多行元组之间不能用空格分隔");
        assert_eq!(sql.matches('?').count(), params.len(), "占位符个数必须与绑定参数个数相等");
    }

    /// 缺陷二：任一列为空都要占一个位，否则参数个数少于占位符个数
    #[test]
    fn insert_batch_binds_null_for_empty_column() {
        let rows = vec![PlainRow::of(1, Some("a")), PlainRow::of(2, None)];
        let (sql, params) = Gen.gen_insert_batch_sql(&rows);
        assert_eq!(params.len(), 2 * PlainRow::column_names().len());
        assert_eq!(sql.matches('?').count(), params.len());
        assert!(matches!(params[4], ParamValue::Null), "第二行的空 name 也要绑一个参数");
    }

    /// DateTime 且 `fill_on_insert` 的列：空值补当前时间，而不是 NULL（自动填充分支不能被上面改动带跑）
    #[test]
    fn insert_batch_fills_datetime_column_on_insert() {
        let rows = vec![FilledRow::of(1, Some("a")), FilledRow::of(2, Some("b"))];
        let (sql, params) = Gen.gen_insert_batch_sql(&rows);
        assert_eq!(sql.matches('?').count(), params.len());
        assert!(matches!(params[2], ParamValue::DateTime(_)), "create_time 空值应被自动填充");
        assert!(matches!(params[5], ParamValue::DateTime(_)), "create_time 空值应被自动填充");
    }

    /// 单行不产生分隔符，旧实现侥幸语法正确：锁住形状，免得放宽后回退
    #[test]
    fn insert_batch_single_row_keeps_one_tuple() {
        let rows = vec![PlainRow::of(7, Some("z"))];
        let (sql, params) = Gen.gen_insert_batch_sql(&rows);
        assert_eq!(sql, "insert into t_batch_row(id,name,create_time) values (?,?,?)");
        assert_eq!(params.len(), 3);
    }

    /// 缺陷一（加固）：大小写敏感库下，批量插入的列名必须与单条/查询侧同口径转义，
    /// 且列名与绑定参数同源 —— 占位符个数恒等于参数个数，不因稀疏行错位。
    #[test]
    fn insert_batch_quotes_columns_when_case_sensitive() {
        let rows = vec![CaseRow::of(1, Some("a")), CaseRow::of(2, None)];
        let (sql, params) = QuoteGen.gen_insert_batch_sql(&rows);
        assert_eq!(
            sql,
            "insert into `t_batch_row`(`id`,`name`,`create_time`) values (?,?,?),(?,?,?)"
        );
        assert_eq!(sql.matches('?').count(), params.len(), "占位符个数必须与绑定参数个数相等");
    }

    /// M58 建议2：大小写敏感实体的 `update_by_key` 必须能取到实体真值——
    /// 修复前 `get_value_by_column_name("`name`")` 落 `_ => Null` → SET 为空 →
    ///   拼出非法 SQL `` update `t_batch_row` set  where `id` = ? ``；
    /// 修复后 `get_value_by_column_name("name")` 命中真值 → `` SET `name` = ? `` 正常。
    #[test]
    fn update_by_key_case_sensitive_binds_real_values_not_null() {
        let row = CaseRow::of(1, Some("real_value"));
        let (sql, params) = QuoteGen.gen_update_by_key_sql(&row);
        // 修复前 SET 为空，此处必出现双空格 "set  where"
        assert!(
            !sql.contains("set  where"),
            "M58：大小写敏感实体 update_by_key 的 SET 不得为空（修复前恒空导致非法 SQL）"
        );
        // SET 列名用转义物理名，与 insert / select 侧同口径
        assert!(sql.contains("`name` = ?"), "SET 列名应使用转义后的物理名");
        // 主键跳过，params[0] = name 列值（而非 NULL）
        assert!(
            matches!(&params[0], ParamValue::String(v) if v == "real_value"),
            "参数应是实体真值，而不是因 lookup 失败而得到的 NULL"
        );
    }

    /// M58 建议2：大小写敏感实体的 `gen_update_sql`（即 `update` / `update_with_null`）同样
    /// 必须能取到真值，不得因 lookup 失败导致空 SET 而 `Err`。
    /// 修复前：`update` 路径下稀疏实体全列 lookup 转义名 → Null → SET 空 → `Err`；
    /// 修复后：`name = Some("real_value")` 的列正确进 SET。
    #[test]
    fn update_sql_case_sensitive_binds_real_values_not_null() {
        let row = CaseRow::of(1, Some("real_value"));
        let qw = QueryWrapper::<CaseRow>::new().eq("id", 1i64);
        let result = QuoteGen.gen_update_sql(&row, &qw, false);
        assert!(
            result.is_ok(),
            "M58：修复后大小写敏感实体的 update 不应 Err（修复前 SET 为空）"
        );
        let (sql, params) = result.unwrap();
        // gen_update_sql 不跳过主键，params 顺序: [id, name, ...where_params]
        assert!(sql.contains("`name` = ?"), "非空列应进 SET，列名使用转义物理名");
        assert!(
            matches!(&params[1], ParamValue::String(v) if v == "real_value"),
            "name 参数应是实体真值（params[1]），修复前恒为 NULL"
        );
    }
}
