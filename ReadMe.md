**简体中文**

<div align="center">

# Huiyu DB Mapper

**纯 Rust · 异步 · 类 MyBatis-Plus 的多数据库持久层框架**

一份 `Entity` / `Mapper` + `QueryWrapper`，宏在编译期生成 SQL，运行期按 feature 切换数据库方言

[![Rust 2024](https://img.shields.io/badge/Rust-2024-dea584?logo=rust)](https://www.rust-lang.org/)
[![crates.io](https://img.shields.io/crates/v/huiyu-db-mapper.svg)](https://crates.io/crates/huiyu-db-mapper)
[![License](https://img.shields.io/badge/License-Apache--2.0-blue)](LICENSE-APACHE.txt)
[![Databases](https://img.shields.io/badge/Databases-8%20dialects-0d9488)](#数据库支持矩阵)

</div>

---

## 这是什么

Huiyu DB Mapper 把「SQL 构造」与「连接管理 / 语句执行」彻底分开：业务侧只需声明实体 `#[derive(Entity)]`、映射 `#[derive(Mapping)]` 与 `#[mapper(Entity)]`，用链式 `QueryWrapper` 表达 where / order / set 条件；框架在编译期展开 CRUD SQL，运行期由 `DbTypeWrapper` 按已注册的数据源分发到对应方言的 `SqlGenerator` 与 `Executor`。

连接池基于 **deadpool**（Oracle 11g 适配使用 r2d2），每种数据库独立成一个 crate，通过 Cargo feature 按需编译。多数据源用名称索引，`#[datasource("name")]` 切换作用域，`transactional!` 借助 `task_local` 连接作用域开启 `BEGIN / COMMIT / ROLLBACK`，业务代码无需手动传递连接对象。

## 为什么选 Huiyu DB Mapper

| 亮点 | 说明 |
|------|------|
| **一套实体与 Wrapper，多数据库方言** | `QueryWrapper` 统一产出 `?` 占位符，core 在下发前按方言翻译为 `$n`（PostgreSQL / Kingbase / GaussDB）或 `:n`（Oracle）；分页、大小写敏感转义与主键回写由各 SQL 生成器负责，换库不动业务代码 |
| **编译期宏生成 CRUD** | `#[mapper]` 一键展开 `select` / `select_page` / `insert` / `insert_batch` / `update` / `update_with_null` / `delete` 及按主键系列方法；`select_impl!` / `execute_impl!` 支持自定义 SQL 与 `#{qw}` 条件拼接 |
| **国产数据库纯 Rust 驱动** | 金仓 KingbaseES 走官方 `rust-kingbase`，GaussDB / openGauss 走官方 `tokio-gaussdb`，达梦走纯 Rust 线协议驱动 `dm-rust`，无需 JDBC / ODBC 桥接或安装数据库客户端（Oracle 11g 除外） |
| **多数据源与事务宏** | `DbTypeWrapper::register_dbs` 注册任意个命名数据源，`#[datasource("name")]` 指定作用域，`transactional!` 返回 `Result` 决定提交或回滚 |
| **按需编译、按职责拆包** | 未开启的 feature 不引入驱动依赖；core / macros / impl / 方言适配 / 门面 crate 分层清晰，可单独测试与发布 |

## 数据库支持矩阵

| 数据库 | 适配 crate | 底层驱动 | 状态 | 备注 |
|--------|-----------|---------|------|------|
| SQLite | `huiyu-db-mapper-sqlite` | `rusqlite` + `deadpool-sqlite` | ✅ | 文件路径作为 URL |
| MySQL | `huiyu-db-mapper-mysql` | `mysql_async` | ✅ | `mysql://user:pwd@host:3306/db` |
| PostgreSQL | `huiyu-db-mapper-postgres` | `tokio-postgres` + `deadpool-postgres` | ✅ | 支持 `?` → `$n` 翻译 |
| Oracle (>12) | `huiyu-db-mapper-oracle` | `oracle-rs` + `deadpool-oracle` | ✅ | 无需 Instant Client |
| Oracle 11g | `huiyu-db-mapper-oracle11g` | `oracle` + `r2d2-oracle` | ✅ | 需安装 Oracle Instant Client 并配置环境变量 |
| Dameng（达梦） | `huiyu-db-mapper-dameng` | `dm-rust` | ✅ | DM8 纯 Rust 二进制线协议，无需 ODBC 客户端；默认开启 TLS（rustls） |
| KingbaseES（金仓） | `huiyu-db-mapper-kingbase` | `tokio-kingbase`（官方原生驱动） | ✅ | PG 兼容模式；驱动为 git 源 |
| GaussDB / openGauss | `huiyu-db-mapper-gaussdb` | `tokio-gaussdb`（官方原生驱动） | ✅ | PG 兼容模式；`NUMERIC` 按二进制协议自实现 |

## 功能清单

- [x] 多数据源切换
- [x] 事务
- [x] 分页
- [x] 查询
- [x] 更新
- [x] 删除
- [x] 插入
- [x] 自定义查询

## 30 秒上手

**1）依赖门面 crate，按需开启数据库 feature：**

```toml
[dependencies]
huiyu-db-mapper = { version = "0.1.6", features = ["sqlite"] }
# 也可组合多个：features = ["postgres", "mysql", "gaussdb", "dameng"]
# kingbase 需使用本地工作区（crates.io 0.1.6 暂不含该 feature，见注意事项 7）
```

**2）注册数据源（启动时执行一次）：**

```rust
use huiyu_db_mapper::huiyu_db_mapper_core::base::config::DbConfig;
use huiyu_db_mapper::huiyu_db_mapper_core::base::db_type::DbType;
use huiyu_db_mapper::huiyu_db_mapper_impl::query::db_type_wrapper::DbTypeWrapper;

fn init_db() {
    let config = DbConfig::new(
        DbType::Sqlite,
        "sqlite".to_string(),
        Some("E:\\test\\dbname.db".to_string()),
        None,
        None,
    );
    DbTypeWrapper::register_dbs(vec![config]).expect("Failed to register db");
}
```

**3）定义实体与 Mapper：**

```rust
use huiyu_db_mapper::huiyu_db_mapper_macros::{Entity, mapper};

#[derive(Clone, Debug, Default, Entity)]
#[table(name = "t_role")]
pub struct RoleEntity {
    #[id(column = "id")]
    pub id: Option<String>,
    #[field(column = "role_name")]
    pub role_name: Option<String>,
}

#[mapper(RoleEntity)]
pub struct RoleMapper;
```

**4）链式条件查询 / 事务：**

```rust
#[datasource("sqlite")]
async fn queries() -> Result<(), DatabaseError> {
    let qw = QueryWrapper::<RoleEntity>::new()
        .eq(RoleEntity::ROLE_NAME, "admin")
        .order_by(RoleEntity::ID, false);
    let roles = RoleMapper::select(&qw).await?;

    let res = transactional!({
        RoleMapper::insert(&mut new_role).await?;
        Ok(())
    })?;
    Ok(())
}
```

**5）运行内置示例：**

```powershell
cargo run -p huiyu-db-mapper-example
```

### 数据源注册示例

```rust
fn init_postgres(){
    println!("init postgres");
//     postgresql://user:pass@localhost:5432/mydb?sslmode=require
    let db_config_postgres = DbConfig::new(DbType::Postgres,
                                           "postgres".to_string(),
                                           Some("postgresql://user:pass@localhost:5432/dbname".to_string()),
                                           None,
                                           None,
    );
    DbTypeWrapper::register_dbs(vec![db_config_postgres]).expect("Failed to register db");
}
fn init_mysql(){
    println!("init mysql");
    // "mysql://root:password@localhost:3306/mydb"
    let db_config_mysql = DbConfig::new(DbType::Mysql,
                                        "mysql".to_string(),
                                        Some("mysql://root:123456@10.150.6.7:3306/dbname".to_string()),
                                        None,None
    );
    DbTypeWrapper::register_dbs(vec![db_config_mysql]).expect("Failed to register db");
}
fn init_sqlite(){
    println!("init sqlite");
    let db_config_sqlite = DbConfig::new(
        DbType::Sqlite,
        "sqlite".to_string(),
        Some("E:\\test\\dbname.db".to_string()),
        None,
        None
    );
    DbTypeWrapper::register_dbs(vec![db_config_sqlite]).expect("Failed to register db");
}

fn init_oracle(){
    println!("init oracle");
    let db_config_oracle = DbConfig::new(DbType::Oracle,
                                        "oracle".to_string(),
                                        Some("localhost:1521/orcl".to_string()),
                                        Some("user".to_string()),Some("password".to_string()),
    );
    DbTypeWrapper::register_dbs(vec![db_config_oracle]).expect("Failed to register db");
}

fn init_kingbase(){
    println!("init kingbase");
    // kingbase://user:pwd@localhost:54321/dbname?sslmode=disable
    let db_config_kingbase = DbConfig::new(DbType::Kingbase,
                                          "kingbase".to_string(),
                                          Some("kingbase://system:kingbase@localhost:54321/test?sslmode=disable".to_string()),
                                          None,
                                          None,
    );
    DbTypeWrapper::register_dbs(vec![db_config_kingbase]).expect("Failed to register db");
}

fn init_gaussdb(){
    println!("init gaussdb");
    // gaussdb://user:pwd@localhost:5433/dbname?sslmode=disable
    let db_config_gaussdb = DbConfig::new(DbType::Gaussdb,
                                          "gaussdb".to_string(),
                                          Some("gaussdb://gaussdb:Gaussdb%40123@localhost:5433/postgres?sslmode=disable".to_string()),
                                          None,
                                          None,
    );
    DbTypeWrapper::register_dbs(vec![db_config_gaussdb]).expect("Failed to register db");
}
```

其中 URL 格式为：

| 名称 | url格式 |
|------|-----------------|
|mysql| mysql://localhost:3306/mydb |
|postgres| postgresql://localhost:5432/mydb?sslmode=require |
|kingbase| kingbase://user:pwd@localhost:54321/mydb?sslmode=disable（省略端口默认 54321） |
|gaussdb| gaussdb://user:pwd@localhost:5433/mydb?sslmode=disable（省略端口默认 5432，建议显式指定；密码中的 `@` 需写成 `%40`） |
|dameng| dm://SYSDBA:SYSDBA001@localhost:5236/SYSDBA?ssl_verify=false（省略端口默认 5236；也支持 `dameng://`、JDBC 风格 `dm://host:port?schema=...` 与 `host=... port=... user=... password=...` 形式） |
|oracle|       host:port/service_name|
|oracle|             host/service_name|
|oracle|            host:port:sid|
|oracle|           //host:port/service_name |

## 可选能力（Cargo Features）

| Feature | 作用 |
|---------|------|
| `sqlite` | 启用 SQLite 适配（`rusqlite` bundled） |
| `mysql` | 启用 MySQL 适配（`mysql_async`） |
| `postgres` | 启用 PostgreSQL 适配（`tokio-postgres`） |
| `oracle` | 启用 Oracle (>12) 适配（`oracle-rs`） |
| `oracle11g` | 启用 Oracle 11g 适配（需 Instant Client） |
| `dameng` | 启用达梦适配（纯 Rust 驱动 `dm-rust`，无需安装达梦 ODBC 客户端） |
| `kingbase` | 启用金仓 KingbaseES 适配（`tokio-kingbase`，PG 兼容模式） |
| `gaussdb` | 启用 GaussDB / openGauss 适配（`tokio-gaussdb`，PG 兼容模式） |

未开启的 feature 不参与编译，也不会引入对应数据库驱动依赖。

## 工作区结构

应用侧只需依赖门面 crate `huiyu-db-mapper`；框架按职责拆分：

| crate | 职责 |
|-------|------|
| `huiyu-db-mapper` | 门面 crate，按 feature 统一导出与重导出各适配 |
| `huiyu-db-mapper-core` | 核心抽象：`DbType` / `DbConfig` / `ParamValue` / `Executor` / `SqlGenerator` / `DbRegister` 与数据源管理 |
| `huiyu-db-mapper-macros` | `#[mapper]` / `#[datasource]` / `#[transactional]` / `#[derive(Mapping)]` / `#[derive(Entity)]` 等过程宏 |
| `huiyu-db-mapper-impl` | `DbTypeWrapper` 分发层，将注册、SQL 生成、执行按 `DbType` 路由到各方言 |
| `huiyu-db-mapper-sqlite` / `-mysql` / `-postgres` | SQLite / MySQL / PostgreSQL 适配 |
| `huiyu-db-mapper-oracle` / `-oracle11g` | Oracle (>12) 与 Oracle 11g 适配 |
| `huiyu-db-mapper-dameng` / `-kingbase` / `-gaussdb` | 达梦 / 金仓 / GaussDB 适配 |
| `huiyu-db-mapper-example` | 实机示例集（实体、Mapper、Controller 与测试用例） |

## 查询功能

### QueryWrapper 查询条件构造器

| 名称 | 用法 |
|------|------|
| eq | 等于 (=) |
| ne | 不等于 (<>) |
| lt | 小于 (<) |
| le | 小于等于 (<=) |
| gt | 大于 (>) |
| ge | 大于等于 (>=) |
| between | 在两者之间 (between ... and ...) |
| like | 模糊匹配，支持通配符 (like '%...%') |
| likeLeft | 左模糊匹配 (like '%...') |
| likeRight | 右模糊匹配 (like '...%') |
| notLike | 不匹配指定模式 (not like) |
| notLikeLeft | 不匹配左模糊模式 (not like '%...') |
| notLikeRight | 不匹配右模糊模式 (not like '...%') |
| in | 在指定集合中 (in (...)) |
| inSql | 使用子查询作为 in 的条件 (in (select ...)) |
| notIn | 不在指定集合中 (not in (...)) |
| notInSql | 使用子查询作为 not in 的条件 (not in (select ...)) |
| isNotNull | 不为空 (is not null) |
| isNull | 为空 (is null) |
| applySql | 直接拼接自定义 SQL 片段 |
| existsSql | 使用 exists 子查询 (exists (select ...)) |
| notExistsSql | 使用 not exists 子查询 (not exists (select ...)) |
| or_wrapper | 以 OR 逻辑包裹一组条件 |
| and_wrapper | 以 AND 逻辑包裹一组条件 |
| set | **update SET 侧**：本次调用把指定列写成指定值 |
| set_null | **update SET 侧**：本次调用把指定列写成 NULL |
| set_when | set 的条件版，condition 为 false 时不登记 |
| set_null_when | set_null 的条件版 |

```rust
    let mut query_wrapper = QueryWrapper::<RoleEntity>::new();
    query_wrapper = query_wrapper.eq("id", 1);
    query_wrapper = query_wrapper.ne(RoleEntity::ROLE_NAME, "role_001");
    query_wrapper = query_wrapper.gt(RoleEntity::STATUS, 0);
    query_wrapper = query_wrapper.lt(RoleEntity::STATUS, 1);
    query_wrapper = query_wrapper.order_by(RoleEntity::STATUS, false);
    
    query_wrapper = query_wrapper.or_wrapper(|mut query_wrapper1| {
        query_wrapper1 = query_wrapper1.eq(RoleEntity::ID, 1);
        query_wrapper1 = query_wrapper1.eq(RoleEntity::ROLE_NAME, 1);
        query_wrapper1
    });
```
生成sql:
```
select id,role_name,role_code,description,sort_order,status,is_system,create_time,update_time from 
t_role where id = ?  AND  role_name != ?  AND  status > ?  AND  status < ?  AND  (id = ?  OR  role_name = ?) order by status DESC
```

#### SET 侧点名列：set / set_null

`update(e, qw)` 只把 e 里**非 None** 的字段拼进 SET，`e.col = None` 的语义是「这一列我不提」，
所以这条路**写不出 NULL**（误用症状是假成功：接口回成功、库里一个字没少）。
想在某一次调用里把指定列清成 NULL，用 `set_null` 点名——粒度落在**调用**上，
不像 `#[field(update_null = true)]` 那样是列的属性（一挂上就连坐该实体的所有写路径）：
```rust
    // 重新诊断：状态置 0、诊断四列写回 NULL，其余列一概不进 SET
    // 不必先 select_by_key 读整行，也不必守主键
    EcgCaseMapper::update(
        &EcgCaseEntity::default(),
        QueryWrapper::<EcgCaseEntity>::new()
            .eq(EcgCaseEntity::ID, id)
            .set(EcgCaseEntity::DIAG_STATUS, 0i8)
            .set_null(EcgCaseEntity::DIAGNOSIS)
            .set_null(EcgCaseEntity::DIAGNOSIS_DOCTOR)
            .set_null(EcgCaseEntity::DIAGNOSIS_TIME)
            .set_null(EcgCaseEntity::REPORT_PATH),
    ).await?;
```
生成sql:
```
update t_ecg_case set diag_status = ?,diagnosis = ?,diagnosis_doctor = ?,diagnosis_time = ?,report_path = ? where id = ?
```
规则：
- 点名列一律追加进 SET，且走与实体列同一套大小写敏感转义口径；
- 点名列与实体侧同列时**以点名为准**（实体侧让位），不会拼出 `set a = ?, a = ?`；
- 点名**不算 where 条件**：只点名不写条件依旧被拒（见「注意事项」）；
- `set`/`set_null` 只被 update 消费，传给 `select` / `delete` 的 wrapper 里这一段被忽略。

## 宏

### mapper宏
```rust
#[mapper(RoleEntity)]
pub struct RoleMapper;
```
这样该mapper就具有以下方法,其中RoleEntity是实体类，由Entity宏标注
```rust
// select * from $table_name where $id = ?
async fn select_by_key(key: &E::K) -> Result<Option<E>, DatabaseError>;

// select * from $table_name where $id in (?,...)
async fn select_by_keys(keys: &Vec<E::K>) -> Result<Vec<E>, DatabaseError>;

// delete from $table_name where $id = ?
async fn delete_by_key(key: &E::K) -> Result<u64, DatabaseError>;

// delete from $table_name where $id in (?,...)
async fn delete_by_keys(keys: &Vec<E::K>) -> Result<u64, DatabaseError>;

// update $table_name set $column_name = ? where id = ?
async fn update_by_key(e: &E) -> Result<u64, DatabaseError>;

// insert $table_name into ($id,$column,...) values (?,?,...)
async fn insert(e: &mut E) -> Result<Option<E::K>, DatabaseError>;

// insert $table_name into ($id,$column,...) values (?,?,...),(?,?,...)
async fn insert_batch(entities: Vec<E>) -> Result<u64, DatabaseError>;

// select count(*) from (select * from $table_name where $column = ? ...)
// select * from $table_name where $column = ? ... limit ?,?
async fn select_page<'a>(page: Page,query_wrapper: &QueryWrapper<'a, E>,) -> Result<PageRes<E>, DatabaseError>;

// select * from $table_name where $column = ? ...
async fn select<'a>(query_wrapper: &QueryWrapper<'a, E>,) -> Result<Vec<E>, DatabaseError>;

// select * from $table_name where $column = ? ... limit 1
async fn select_one<'a>(query_wrapper: &QueryWrapper<'a, E>,) -> Result<Option<E>, DatabaseError>;

// update $table_name set $column_name = ? where $column = ? ...
// 只拼非 None 字段 ⇒ 写不出 NULL；要按调用粒度清列，在 query_wrapper 上用 set / set_null
async fn update<'a>(e: &E, query_wrapper: &QueryWrapper<'a, E>,) -> Result<u64, DatabaseError>;

// update $table_name set **全部列** = ? where $column = ? ...
// 三条硬要求：1) SET 是实体全部列，传稀疏实体会把未填的列一并抹成 NULL，必须先读整行；
// 2) 主键也在 SET 里，调用方必须自己保证 e.key() 非空，否则提交的是 id = NULL；
// 3) query_wrapper 为空返回 Err（不会静默全表更新）
async fn update_with_null<'a>(e: &E, query_wrapper: &QueryWrapper<'a, E>,) -> Result<u64, DatabaseError>;

// delete from $table_name where $column = ? ...
// query_wrapper 为空返回 Err（不会静默全表删除）
async fn delete<'a>(query_wrapper: &QueryWrapper<'a, E>) -> Result<u64, DatabaseError>;
```

### transactional 事务宏
```rust
    let res = transactional!({
        UserRoleMapper::insert(&mut user_role1).await?;
        UserRoleMapper::insert(&mut user_role2).await?;
        Ok(())
    })?;
```
### datasource 数据源宏
```rust
#[datasource("sqlite")]
async fn queries()->Result<(),DatabaseError>{
}
```
queries方法里面的数据库操作都会使用sqlite名称的数据源
### Mapping 查询返回映射宏
```rust
use huiyu_db_mapper::huiyu_db_mapper_macros::Mapping;

#[derive(Default,Mapping,Serialize,Deserialize)]
pub struct RoleDTO{
    pub id: Option<String>,
    pub username: Option<String>,
}
```
必须是struct，成员必须Option,搭配select_impl使用
### Entity 实体宏
```rust
use huiyu_db_mapper::huiyu_db_mapper_macros::Entity;
#[derive(Clone, Debug, Default, Serialize, Deserialize, Entity)]
#[table(name = "t_role")]
pub struct RoleEntity {
    #[id(column = "id")]
    pub id: Option<String>,  // 角色ID，varchar主键

    #[field(column = "role_name")]
    pub role_name: Option<String>,  // 角色名称

    #[field(column = "role_code")]
    pub role_code: Option<String>,  // 角色编码
}
```
指定表名，指定id和列名

### select_impl 自定义查询宏
```rust
impl RoleMapper {
    select_impl! {

        #[select("select * from t_role where id = ?")]
        async fn query_role_dtos(id: String) -> Result<Vec<RoleDTO>, DatabaseError>;

        #[select("select * from t_role where id = ?")]
        async fn query_role_page(page: Page, name: String) -> Result<PageRes<RoleDTO>, DatabaseError>;
        
        #[select("select * from t_role where role_code = ? and status = ?")]
        async fn query_role_first(name: String, status: i8) -> Result<Option<RoleDTO>, DatabaseError>;
        
        #[select("select role_name from t_role where role_code = ? and status = ?")]
        #[value]   // 标记为简单值类型
        async fn query_role_name(name: String, status: i8) -> Result<Option<String>, DatabaseError>;
        
        #[select("select * from t_role where 1=1  #{qw}")]
        async fn query_role_dtos_by_query_wrapper<'a>(name:String,query_wrapper: &OccupyQueryMapper<'a>) -> Result<Vec<RoleDTO>, DatabaseError>;
        
        #[select("select * from t_role  where 1=1  #{qw}")]
        async fn query_role_page_query_wrapper<'a>(page: Page,name:String,name1:String,   query_wrapper: &OccupyQueryMapper<'a>) -> Result<PageRes<RoleDTO>, DatabaseError>;
        
        #[select("select * from t_role where name like concat('%',?@,'%')  #{qw}")]
        async fn query_role_first_query_wrapper<'a>(name:String,query_wrapper: &OccupyQueryMapper<'a>) -> Result<Option<RoleDTO>, DatabaseError>;
        
        #[select("select role_name from t_user u left join t_user_role ur on ur.user_id = u.id left join t_role r on r.id = ur.role_id where 1=1 and #{qw}")]
        #[value]   // 标记为简单值类型
        async fn query_role_name_query_wrapper<'a>(name:String,query_wrapper: &OccupyQueryMapper<'a>) -> Result<Option<String>, DatabaseError>;
        
        // 支持多个 OccupyQueryMapper 的示例
        #[select("select * from t_role where 1=1 and role_code =?#  #{qw}  #{qw}")]
        async fn query_role_by_multiple_wrappers<'a>(code:String,wrapper1: &OccupyQueryMapper<'a>, wrapper2: &OccupyQueryMapper<'a>) -> Result<Vec<RoleDTO>, DatabaseError>;
    }
    
    execute_impl!{
        #[sql("update t_role set role_code = ? where id = ?  #{qw}  #{qw}")]
        async fn update_role_code(role_code: String, role_code1: String,query_wrapper: &OccupyQueryMapper<'_>,query_wrapper1: &OccupyQueryMapper<'_>) -> Result<u64, DatabaseError>;
        #[sql("create table t_test(id: int)")]
        async fn create_table_test(id: i64) -> Result<u64, DatabaseError>;
        #[sql("CREATE TABLE Employees_?@ (
                EmployeeID INTEGER PRIMARY KEY,
                Name TEXT NOT NULL,
                Age INTEGER
            );
        ")]
        async fn create_table_employees(idx:i64) -> Result<u64, DatabaseError>;
    }
}
```

### 参数值支持
#### 1.普通值.可以多个与？搭配，按顺序替换
#### 2.OccupyQueryMapper，可以多个，通过#{qw}按顺序替换
#### 3.普通值？搭配规则

    [select(select *from where id = ?)]
    ?:参与预编译，后以参数传入
    sql:select *from where id = ?  
    sql执行参数：abc

    [select(select *from t_user where id = ?#)]
    ?#：不参与预编译，先替换后执行,替换时候加单引号,传入参数("abc")
    sql:select *from where id = 'abc'
    sql执行参数：无

    [select(select *from ?@ where id = ?)]
    ?@：不参与预编译，先替换后执行,替换时候不加单引号,传入参数("t_user","1")
    sql:select *from t_user where id = ?
    sql执行参数：1

    [select(select name from ?& where id = ?)]
    ?&：不参与预编译，先替换后执行,替换是增加双引号,传入参数("t_user","1")
    sql:select *from "t_user" where id = ?
    sql执行参数：1

### 返回值支持
#### 1.查询所有
    返回值必须Result<PageRes<T>, DatabaseError>, T必须实现Mapping
#### 2.查询分页
    第一个参数必须为Page,返回值必须Result<PageRes<T>, DatabaseError>, T必须实现Mapping
#### 3.查询单个
    返回值必须为Result<Option<T>, DatabaseError>, T必须实现Mapping
#### 4.查询简单值
    返回值必须为Result<Option<String>, DatabaseError>，必须标记为value

## 文档与示例

- [示例源码](https://github.com/nihility23/huiyu-db-mapper/tree/master/huiyu-db-mapper-example) · [本地示例目录](huiyu-db-mapper-example/src)
- [发布总结 0.1.5（KingbaseES / GaussDB 适配）](huiyu-db-mapper/docs/release/发布总结-0.1.5.md)
- [发布总结 0.1.6（达梦纯 Rust 驱动）](huiyu-db-mapper/docs/release/发布总结-0.1.6.md)

## 许可

**Apache-2.0** —— 详见 [LICENSE-APACHE.txt](LICENSE-APACHE.txt)。

## 未来支持

- [ ] 直接读取配置文件并注册数据源
- [ ] 优化默认数据源

## 注意事项

#### 1.实体及映射成员必须Option包裹
#### 2.事务宏必须返回Result<T,DatasourceError>，以确定是否回滚
#### 3.必须有个名称为default的数据源，后期考虑优化，找不到对应名称使用第一个注册的数据源
#### 4.update / delete 的 query_wrapper 为空时返回 Err，不再 panic，也不会退化成全表更新/删除
#### 5.update 写不出 NULL（None 的列不进 SET）；按调用粒度清列用 query_wrapper.set_null(E::COL)
#### 6.update_with_null 会把全部列（含主键）写进 SET，用错一次的后果是清掉一整行，优先用上面第 5 条
#### 7.crates.io 的 0.1.6 主包不含 `kingbase` feature（`tokio-kingbase` 官方驱动未上架 crates.io，git 依赖无法通过发布校验）；金仓适配可在本地工作区使用，或等待驱动发布后随后续版本提供
#### 8.crates.io 0.1.6 的 `dameng` feature 已切换为纯 Rust 驱动 `dm-rust 0.1.1`，无需安装达梦 ODBC 客户端；URL 兼容原有 `dm://` / `dameng://` 与 JDBC 风格参数
