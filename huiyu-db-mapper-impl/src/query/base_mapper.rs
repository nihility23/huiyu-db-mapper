use crate::query::db_type_wrapper::DbTypeWrapper;
use huiyu_db_mapper_core::base::db_type::DbType;
use huiyu_db_mapper_core::base::entity::{Entity, KeyGenerateType};
use huiyu_db_mapper_core::base::error::DatabaseError;
use huiyu_db_mapper_core::base::page::{Page, PageRes};
use huiyu_db_mapper_core::base::param::ParamValue;
use huiyu_db_mapper_core::pool::datasource::get_datasource_type;
use huiyu_db_mapper_core::query::query_wrapper::QueryWrapper;
use huiyu_db_mapper_core::sql::executor::Executor;
use huiyu_db_mapper_core::sql::sql_generator::{BaseSqlGenerator, QueryWrapperSqlGenerator};

#[allow(async_fn_in_trait)]
pub trait BaseMapper<E>
where
    E: Entity,
{
    // select * from $table_name where $id = ?
    async fn select_by_key(key: &E::K) -> Result<Option<E>, DatabaseError> {
        let k = key.clone();
        Self::exec::<  _,_,_,_, Option<E>>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_select_by_key_sql::<E>(k);
            (db_type,sql,param_vec)
        },async move|(db_type,sql,param_vec)| {
            <DbType as Into<DbTypeWrapper>>::into(db_type).query_one(sql.as_str(),&vec![param_vec.clone()]).await
        }).await
    }

    // select * from $table_name where $id in (?,...)
    async fn select_by_keys(keys: &Vec<E::K>) -> Result<Vec<E>, DatabaseError> {
        let ks = keys.clone();
        Self::exec::< _,_,_,_, Vec<E>>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_select_by_keys_sql::<E>(ks);
            (db_type,sql,param_vec)
        },async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).query_some(sql.as_str(),&param_vec).await
        }).await
    }

    // delete from $table_name where $id = ?
    async fn delete_by_key(key: &E::K) -> Result<u64, DatabaseError> {
        let k = key.clone();
        Self::exec::<  _,_,_,_, u64>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_delete_by_key_sql::<E>(&k);
            (db_type,sql,param_vec)
        }, async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).delete(sql.as_str(),&vec![param_vec.clone()]).await
        }).await
    }

    // delete from $table_name where $id in (?,...)
    async fn delete_by_keys(keys: &Vec<E::K>) -> Result<u64, DatabaseError> {
        let ks = keys.clone();
        Self::exec::< _,_,_,_, u64>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_delete_by_keys_sql::<E>(&ks);
            (db_type,sql,param_vec)
        },async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).delete(sql.as_str(),&param_vec).await
        }).await
    }

    /// update $table_name set $column_name = ? where id = ?
    ///
    /// 只把非 None 列写进 SET（主键不进 SET、只当条件）⇒ `e.col = None` 的语义是「这一列我不提」，
    /// 这条路写不出 NULL，误用症状是**假成功**（接口回成功、库里一个字没少）。
    /// 要清列：用 `update` + `QueryWrapper::set_null(E::COL)` 按调用粒度点名，或给列挂
    /// `#[field(update_null = true)]`（后者是列属性，会连坐该实体的所有写路径）。
    async fn update_by_key(e: &E) -> Result<u64, DatabaseError> {
        Self::exec::< _,_,_, _, u64>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_update_by_key_sql::<E>(&e);
            (db_type,sql,param_vec)
        },async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).update(sql.as_str(),&param_vec).await
        }).await
    }

    // insert $table_name into ($id,$column,...) values (?,?,...)
    async fn insert(e: &mut E) -> Result<Option<E::K>, DatabaseError> {
        let key_info = E::key_info();
        if key_info.is_none() {
            Self::exec::< _,_,_, _, Option<E::K>>(|db_type: DbType|{
                let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_insert_one_sql::<E>(&e);
                (db_type,sql,param_vec)
            },async |(db_type,sql,param_vec)|{
                <DbType as Into<DbTypeWrapper>>::into(db_type).insert::<E>(sql.as_str(),&param_vec).await
            }).await?;
            return Ok(None);
        }
        let key_info = key_info.unwrap();
        let key_generate_type = key_info.key_generate_type;
        match key_generate_type {
            KeyGenerateType::None => {
                Self::exec::<  _,_,_, _, Option<E::K>>(|db_type: DbType|{
                    let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_insert_one_sql::<E>(&e);
                    (db_type,sql,param_vec)
                },async |(db_type,sql,param_vec)|{
                    <DbType as Into<DbTypeWrapper>>::into(db_type).insert::<E>(sql.as_str(),&param_vec).await
                }).await?;
                Ok(None)
            }
            KeyGenerateType::AutoIncrement => {
                Self::exec::<  _,_,_, _, Option<E::K>>(|db_type: DbType|{
                    let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_insert_and_get_id_sql::<E>(&e);
                    (db_type,sql,param_vec)
                },async |(db_type,sql,param_vec)|{
                    <DbType as Into<DbTypeWrapper>>::into(db_type).insert::<E>(sql.as_str(),&param_vec).await
                }).await
            }
            KeyGenerateType::UUID => {
                let uuid = uuid::Uuid::new_v4().to_string().replace("-", "");
                e.set_value_by_column_name(key_info.column_name, uuid.clone().into());

                Self::exec::<  _,_,_, _, Option<E::K>>(|db_type: DbType|{
                    let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_insert_one_sql::<E>(&e);
                    (db_type,sql,param_vec)
                },async |(db_type,sql,param_vec)|{
                    <DbType as Into<DbTypeWrapper>>::into(db_type).insert::<E>(sql.as_str(),&param_vec).await
                }).await?;
                let key = Some(ParamValue::String(uuid).into());
                Ok(key)
            }
            KeyGenerateType::UseGeneratedKeys => {
                Err(DatabaseError::NotSupportedError("Key Generate Type [UseGeneratedKeys]".to_string()))
            }
            KeyGenerateType::Sequence => {
                Err(DatabaseError::NotSupportedError("Key Generate Type UseGeneratedKeys [Sequence]".to_string()))
            }
        }
    }

    // insert $table_name into ($id,$column,...) values (?,?,...),(?,?,...)
    async fn insert_batch(entities: Vec<E>) -> Result<u64, DatabaseError> {
        Self::exec::<  _,_,_, _, u64>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_insert_batch_sql::<E>(&entities);
            (db_type,sql,param_vec)
        },async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).insert_batch::<E>(sql.as_str(),&param_vec).await
        }).await

    }

    // select count(*) from (select * from $table_name where $column = ? ...)
    // select * from $table_name where $column = ? ... limit ?,?
    async fn select_page<'a>(
        page: Page,
        query_wrapper: &QueryWrapper<'a, E>,
    ) -> Result<PageRes<E>, DatabaseError> {
        Self::exec::<  _,_,_, _, PageRes<E>>(|db_type: DbType|{
            let (query_sql, total_sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_page_sql::<E>(&page, query_wrapper);
            (db_type,query_sql,total_sql,param_vec,page.page_size)
        },async |(db_type,query_sql,total_sql,param_vec,page_size)|{
            let total_param_vec = param_vec[0..param_vec.len()-2].to_vec();
            let total = <DbType as Into<DbTypeWrapper>>::into(db_type).query_count(total_sql.as_str(), &total_param_vec).await?;
            let list = <DbType as Into<DbTypeWrapper>>::into(db_type).query_some(query_sql.as_str(), &param_vec).await?;
            Ok(PageRes::new_from_records(total, page_size, list))
        }).await
    }

    // select * from $table_name where $column = ? ...
    async fn select<'a>(
        query_wrapper: &QueryWrapper<'a, E>,
    ) -> Result<Vec<E>, DatabaseError> {
        Self::exec::<  _,_,_, _, Vec<E>>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_query_sql::<E>(query_wrapper);
            (db_type,sql,param_vec)
        },async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).query_some(sql.as_str(),&param_vec).await
        }).await
    }

    // select * from $table_name where $column = ? ... limit 1
    async fn select_one<'a>(
        query_wrapper: &QueryWrapper<'a, E>,
    ) -> Result<Option<E>, DatabaseError> {
        Self::exec::<  _,_,_, _, Option<E>>(|db_type: DbType|{
            let (sql, param_vec) = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_query_sql::<E>(query_wrapper);
            (db_type,sql,param_vec)
        },async |(db_type,sql,param_vec)|{
            <DbType as Into<DbTypeWrapper>>::into(db_type).query_one(sql.as_str(),&param_vec).await
        }).await

    }

    /// update $table_name set $column_name = ? where $column = ? ...
    ///
    /// SET 只取**非 None** 字段 ⇒ `None` 的语义是「这一列我不提」，因此本方法**写不出 NULL**。
    /// 要在某一次调用里把指定列清成 NULL，用 `query_wrapper.set_null(E::COL)` 点名（粒度落在调用上，
    /// 不连坐同一实体的其它写路径）；`set(E::COL, value)` 同理可只写指定列的指定值。
    /// where 为空（wrapper 没带任何条件）返回 `Err`，不会退化成全表更新。
    async fn update<'a>(
        e: &E,
        query_wrapper: &QueryWrapper<'a, E>,
    ) -> Result<u64, DatabaseError> {

        Self::exec::<  _,_,_, _, u64>(|db_type: DbType|{
            let sql = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_update_sql::<E>(e, query_wrapper, false);
            (db_type,sql)
        },async |(db_type,sql)|{
            let (sql, param_vec) = sql?;
            <DbType as Into<DbTypeWrapper>>::into(db_type).update(sql.as_str(),&param_vec).await
        }).await
    }

    /// update $table_name set **全部列** = ? where $column = ? ...
    ///
    /// 与 [`BaseMapper::update`] 的分工：`update` 跳过 None（所以写不出 NULL），本方法把 None 直接写成 NULL。
    ///
    /// 三条硬要求，用错一次的后果是清掉一整行：
    /// 1. SET 是实体的**全部列**，不是本次点名的几列 ⇒ 传入稀疏实体会把未填的列一并抹成 NULL；
    ///    要清列必须先把整行读回来（`select_by_key` / `select_one`）再改，代价是一个读-改-写的并发覆盖窗口。
    /// 2. **主键也在 SET 里**（本路径不跳过 `is_primary_key`）⇒ 调用方必须自己保证 `e.key()` 非空，
    ///    否则提交的就是 `id = NULL`。
    /// 3. where 取自 `query_wrapper`，**空 wrapper 不再 panic**（旧实现在此 `.unwrap()`），返回 `Err`。
    ///
    /// 只想清某几列时优先用 `update` + `query_wrapper.set_null(E::COL)` 点名：既不必读整行、
    /// 也不必守主键，并发覆盖窗口同时消失。
    async fn update_with_null<'a>(
        e: &E,
        query_wrapper: &QueryWrapper<'a, E>,
    ) -> Result<u64, DatabaseError> {
        Self::exec::<  _,_,_, _, u64>(|db_type: DbType|{
            let sql = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_update_sql::<E>(e, query_wrapper, true);
            (db_type,sql)
        },async |(db_type,sql)|{
            let (sql, param_vec) = sql?;
            <DbType as Into<DbTypeWrapper>>::into(db_type).update(sql.as_str(),&param_vec).await
        }).await
    }

    /// delete from $table_name where $column = ? ...
    ///
    /// where 为空（wrapper 没带任何条件）返回 `Err`，不会退化成全表删除。
    async fn delete<'a>(query_wrapper: &QueryWrapper<'a, E>) -> Result<u64, DatabaseError> {
        Self::exec::<  _,_,_, _, u64>(|db_type: DbType|{
            let sql = <DbType as Into<DbTypeWrapper>>::into(db_type).gen_delete_sql::<E>(query_wrapper);
            (db_type,sql)
        },async |(db_type,sql)|{
            let (sql, param_vec) = sql?;
            <DbType as Into<DbTypeWrapper>>::into(db_type).delete(sql.as_str(),&param_vec).await
        }).await
    }
    
    async fn exec<F,P,BF,Fut,T>(f: F, bf: BF) -> Result<T, DatabaseError>
    where
        F: FnOnce(DbType) -> P,
        BF: FnOnce(P) -> Fut ,  // BF 返回 Future
        Fut: Future<Output = Result<T, DatabaseError>>,

    {
        let db_type = get_datasource_type()?;
        let p = f(db_type);
        bf(p).await  // 直接 await 异步函数
    }
}

