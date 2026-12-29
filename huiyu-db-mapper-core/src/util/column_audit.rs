//! 列完整性审计（advice §21 框架侧能力）
//!
//! `entity!`/derive(Entity) 只映射**显式声明**的列；`..Default::default()` 构造的实体
//! 会让未声明列既不写也不报错，落库取 DB 默认值——业务想落的值静默丢失。
//! 本模块提供一组与具体实体无关的纯工具，让业务侧的类型化实体宏能在**编译期**锁定列集：
//! 改动列名 / 删列 / 漏列在编译期即报，不再等到读回才发现。
//!
//! 典型用法（业务侧 `entity!` 严格模式）：
//! ```ignore
//! const DECLARED: &[&str] = &["username", "points"];
//! const LOCKED: &[&str] = &["username", "points"];
//! huiyu_db_mapper::huiyu_db_mapper_core::assert_columns_locked!(DECLARED, LOCKED);
//! ```

/// 编译期字符串相等（不依赖非 const 的 `str::eq`）。
pub const fn str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// 编译期判断 `name` 是否在 `columns` 中。
pub const fn contains(columns: &[&str], name: &str) -> bool {
    let mut i = 0;
    while i < columns.len() {
        if str_eq(columns[i], name) {
            return true;
        }
        i += 1;
    }
    false
}

/// 运行期：`expected` 中未被 `declared` 覆盖的列（漏声明）。
pub fn missing_columns<'a>(declared: &[&str], expected: &'a [&'a str]) -> Vec<&'a str> {
    expected
        .iter()
        .copied()
        .filter(|c| !contains(declared, c))
        .collect()
}

/// 运行期：`declared` 中不在 `expected` 里的列（多出来的列，通常是新增后未同步锁定清单）。
pub fn unexpected_columns<'a>(declared: &'a [&'a str], expected: &[&str]) -> Vec<&'a str> {
    declared
        .iter()
        .copied()
        .filter(|c| !contains(expected, c))
        .collect()
}

/// 编译期锁定列集：`locked` 中每一列都必须在 `declared` 中出现。
///
/// 传入的两个表达式都必须是 `const &[&str]`。任何漏列 / 改名都会在这里编译失败，
/// 迫使维护者显式更新锁定清单——把「静默丢列」变成「显式确认变更」。
#[macro_export]
macro_rules! assert_columns_locked {
    ($declared:expr, $locked:expr) => {
        const _: () = {
            let mut i = 0;
            while i < $locked.len() {
                assert!(
                    $crate::util::column_audit::contains($declared, $locked[i]),
                    "entity column lock violated: a locked column is missing from the declaration"
                );
                i += 1;
            }
        };
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_is_exact_and_case_sensitive() {
        const COLS: &[&str] = &["id", "source_type", "remark"];
        assert!(contains(COLS, "source_type"));
        assert!(!contains(COLS, "source"));
        assert!(!contains(COLS, "Source_Type"));
        assert!(!contains(&[], "id"));
    }

    #[test]
    fn missing_and_unexpected_are_bidirectional() {
        let declared = ["id", "source_type", "title"];
        let expected = ["id", "source_type", "rule_code", "ref_id"];
        assert_eq!(missing_columns(&declared, &expected), vec!["rule_code", "ref_id"]);
        assert_eq!(unexpected_columns(&declared, &expected), vec!["title"]);
    }

    #[test]
    fn str_eq_handles_empty_and_multibyte() {
        assert!(str_eq("", ""));
        assert!(str_eq("列名", "列名"));
        assert!(!str_eq("列名", "列"));
    }
}
