use crate::base::param::ParamValue;
use std::fmt::Debug;
use crate::query::query::QueryRelation::{And, Or};

// where
#[derive(Debug)]
pub enum QueryItem<'a> {
    Eq(&'a str, ParamValue),
    Ne(&'a str, ParamValue),
    Lt(&'a str, ParamValue),
    Le(&'a str, ParamValue),
    Gt(&'a str, ParamValue),
    Ge(&'a str, ParamValue),
    Between(&'a str, ParamValue, ParamValue),
    Like(&'a str, ParamValue),
    LikeLeft(&'a str, ParamValue),
    LikeRight(&'a str, ParamValue),
    NotLike(&'a str, ParamValue),
    NotLikeLeft(&'a str, ParamValue),
    NotLikeRight(&'a str, ParamValue),
    In(&'a str, Vec<ParamValue>),
    InSql(&'a str, String),
    NotIn(&'a str, Vec<ParamValue>),
    NotInSql(&'a str, String),
    IsNotNull(&'a str),
    IsNull(&'a str),
    ApplySql(&'a str, Vec<ParamValue>),
    ExistsSql(&'a str, Vec<ParamValue>),
    NotExistsSql(&'a str, Vec<ParamValue>),
}

// update set 侧：按**调用**粒度点名的列
// 只被 gen_update_sql 消费；select / delete 路径不看这一段，就像不看 select 列一样
#[derive(Debug)]
pub enum SetItem<'a> {
    // 该列写成本次的值（与实体字段是否 None 无关）
    Set(&'a str, ParamValue),
    // 该列本次写成 NULL
    SetNull(&'a str),
}

impl SetItem<'_> {
    // 点名列的原始列名（与 ColumnInfo::column_name 同口径，未经大小写敏感转义）
    pub fn column(&self) -> &'_ str {
        match self {
            SetItem::Set(column, _) => column,
            SetItem::SetNull(column) => column,
        }
    }
}

// select 列
pub enum SelectType<'a> {
    Select(Vec<&'a str>),
    SelectExcludes(Vec<&'a str>),
    Limit(usize),
    GroupBy(Vec<&'a str>),
}

// order
pub enum OrderByType<'a> {
    OrderByDesc(&'a str),
    OrderByAsc(&'a str),
    OrderBy(&'a str, bool),
}

// 查询关系
#[derive(Debug)]
pub enum QueryRelation {
    And,
    Or,
}

impl QueryRelation {
    pub fn to_sql(&self) -> &'static str {
        match self {
            And => " AND ",
            Or => " OR ",
        }
    }
}

pub struct QueryItemGroup<'a> {
    pub query_item_nodes: Vec<QueryItemNode<'a>>,
    pub relation_type: QueryRelation,
}

pub enum QueryItemNode<'a> {
    Item(QueryItem<'a>),
    ItemGroup(QueryItemGroup<'a>),
}

impl QueryItemGroup<'_> {
    pub fn and() -> Self {
        Self {
            query_item_nodes: Vec::new(),
            relation_type: And,
        }
    }

    pub fn or() -> Self {
        Self {
            query_item_nodes: Vec::new(),
            relation_type: Or,
        }
    }

    pub fn new() -> Self {
        Self::and()
    }

    pub fn clear(&mut self) {
        self.query_item_nodes.clear();
        self.relation_type = And
    }
}

pub struct Query<'a> {
    pub query_group: QueryItemGroup<'a>,
    // update set 侧点名列；不参与 is_empty() 判定——where 是否为空只由 query_group 决定
    pub set_items: Vec<SetItem<'a>>,
    pub select_include_columns: Vec<&'a str>,
    pub select_exclude_columns: Vec<&'a str>,
    pub order_by_types: Vec<(&'a str, bool)>,
    pub group_by_columns: Vec<&'a str>,
    pub limit_size: Option<u64>,
}

impl Query<'_> {
    pub fn is_empty(&self) -> bool {
        self.query_group.query_item_nodes.is_empty()
    }
    pub fn new() -> Self {
        Self {
            query_group: QueryItemGroup::new(),
            set_items: Vec::new(),
            select_include_columns: Vec::new(),
            select_exclude_columns: Vec::new(),
            order_by_types: Vec::new(),
            group_by_columns: Vec::new(),
            limit_size: None,
        }
    }

    pub fn clear(&mut self) {
        self.query_group.clear();
        self.set_items.clear();
        self.select_include_columns.clear();
        self.select_exclude_columns.clear();
        self.order_by_types.clear();
        self.group_by_columns.clear();
        self.limit_size = None;
    }
}

