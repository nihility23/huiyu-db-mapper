use deadpool::managed::{Manager, Metrics, Object, Pool, RecycleError, RecycleResult};
use dm_rust::{ConnectOptions, Connection};
use huiyu_db_mapper_core::base::error::DatabaseError;
use std::time::Duration;

/// 基于 `dm-rust`（纯 Rust DM8 二进制线协议异步驱动）的 deadpool 连接管理器。
///
/// 无需安装达梦 ODBC 驱动或任何 Native 客户端库；驱动内置握手、登录加解密、
/// 语句缓存、事务、TLS（rustls）与 LOB 读写。
#[derive(Clone)]
pub struct DamengConnectionManager {
    opts: ConnectOptions,
}

impl DamengConnectionManager {
    /// 从连接串构造连接管理器。
    ///
    /// 支持以下形式：
    /// - `dm://SYSDBA:SYSDBA001@127.0.0.1:5236/SYSDBA?ssl_verify=false`
    /// - `dameng://...`（自动归一化为 `dm://`）
    /// - `host=127.0.0.1 port=5236 user=SYSDBA password=SYSDBA001`（键值对形式）
    ///
    /// 省略端口时驱动默认使用 `5236`。
    pub fn new(url: &str, timeout: Option<u16>) -> Result<Self, DatabaseError> {
        let normalized = normalize_url(url);
        let mut opts = ConnectOptions::from_url(&normalized).map_err(|e| {
            DatabaseError::ConfigNotFoundError(format!("Invalid dameng connection url: {}", e))
        })?;
        if let Some(timeout) = timeout {
            opts.connect_timeout = Duration::from_secs(timeout as u64);
        }
        Ok(Self { opts })
    }

    /// 使用已解析的 `dm_rust::ConnectOptions` 构造连接管理器，便于按需设置 TLS、压缩、隔离级别等。
    pub fn from_options(opts: ConnectOptions) -> Self {
        Self { opts }
    }

    /// 返回驱动连接选项的只读引用。
    pub fn options_ref(&self) -> &ConnectOptions {
        &self.opts
    }

    /// 返回驱动连接选项的可变引用，供调用方补充 TLS / 会话加密参数。
    pub fn options_mut(&mut self) -> &mut ConnectOptions {
        &mut self.opts
    }
}

pub type DamengPool = Pool<DamengConnectionManager>;
pub type DamengObject = Object<DamengConnectionManager>;

impl Manager for DamengConnectionManager {
    type Type = Connection;
    type Error = dm_rust::Error;

    async fn create(&self) -> Result<Self::Type, Self::Error> {
        Connection::connect(&self.opts).await
    }

    async fn recycle(&self, conn: &mut Self::Type, _: &Metrics) -> RecycleResult<Self::Error> {
        if conn.is_broken() {
            return Err(RecycleError::message("dameng connection is broken"));
        }
        conn.ping().await?;
        Ok(())
    }
}

/// 将框架常用连接串归一化为 `dm-rust` 要求的 `dm://` 形式。
pub fn normalize_url(url: &str) -> String {
    let url = url.trim();
    if let Some(rest) = url
        .strip_prefix("dameng://")
        .or_else(|| url.strip_prefix("dm://"))
    {
        return normalize_scheme_url(rest);
    }
    // 键值对形式：host=... port=... user=... password=... [schema=...] [ssl_verify=...]
    let mut host = "127.0.0.1".to_string();
    let mut port = "5236".to_string();
    let mut user = String::new();
    let mut password = String::new();
    let mut schema: Option<String> = None;
    let mut extras: Vec<String> = Vec::new();
    for pair in url.split(|c: char| c == ' ' || c == '\t' || c == '\n' || c == ';') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "host" | "server" => host = v.to_string(),
            "port" => port = v.to_string(),
            "user" | "uid" | "username" => user = v.to_string(),
            "password" | "pwd" | "pass" => password = v.to_string(),
            "schema" | "dbname" | "database" => schema = Some(v.to_string()),
            "ssl_verify" | "ssl_ca" | "ssl_server_name" => {
                extras.push(format!("{}={}", k, pct_encode(v)));
            }
            _ => {}
        }
    }
    let mut out = format!(
        "dm://{}:{}@{}:{}",
        pct_encode(&user),
        pct_encode(&password),
        host,
        port
    );
    if let Some(schema) = schema {
        out.push('/');
        out.push_str(&pct_encode(&schema));
    }
    if !extras.is_empty() {
        out.push('?');
        out.push_str(&extras.join("&"));
    }
    out
}

/// 清洗 `dm://` / `dameng://` 形式的 JDBC 风格连接串：
/// 忽略 `dm-rust` 不识别的 JDBC 参数，将 `schema` 查询参数转为路径，`useSSL` 映射为 `ssl_verify`。
fn normalize_scheme_url(rest: &str) -> String {
    let (rest, query) = match rest.split_once('?') {
        Some((r, q)) => (r, q),
        None => (rest, ""),
    };
    let (auth, hostpart) = match rest.rsplit_once('@') {
        Some((a, h)) => (a, h),
        None => ("", rest),
    };
    let (hostport, mut path) = match hostpart.split_once('/') {
        Some((h, p)) => (h, p.to_string()),
        None => (hostpart, String::new()),
    };
    let mut extras: Vec<String> = Vec::new();
    for kv in query.split('&').filter(|x| !x.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "schema" => {
                if path.is_empty() {
                    path = v.to_string();
                }
            }
            "ssl_verify" | "ssl_ca" | "ssl_server_name" => extras.push(format!("{}={}", k, v)),
            "useSSL" => {
                let on = v.eq_ignore_ascii_case("true") || v == "1";
                extras.push(format!("ssl_verify={}", if on { "true" } else { "false" }));
            }
            _ => {}
        }
    }
    let mut out = String::from("dm://");
    if auth.is_empty() {
        // dm-rust 的 from_url 要求包含 `user:pass@`，凭据留空由 DbConfig 回填
        out.push_str(":@");
    } else {
        out.push_str(auth);
        out.push('@');
    }
    out.push_str(hostport);
    if !path.is_empty() {
        out.push('/');
        out.push_str(&path);
    }
    if !extras.is_empty() {
        out.push('?');
        out.push_str(&extras.join("&"));
    }
    out
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_dameng_scheme() {
        assert_eq!(
            normalize_url("dameng://SYSDBA:SYSDBA001@127.0.0.1:5236"),
            "dm://SYSDBA:SYSDBA001@127.0.0.1:5236"
        );
    }

    #[test]
    fn normalize_key_value_connection_string() {
        let url =
            normalize_url("host=10.0.0.1 port=5237 user=SYSDBA password=SYSDBA@001 schema=TEST");
        assert_eq!(url, "dm://SYSDBA:SYSDBA%40001@10.0.0.1:5237/TEST");
        let opts = ConnectOptions::from_url(&url).unwrap();
        assert_eq!(opts.host, "10.0.0.1");
        assert_eq!(opts.port, 5237);
        assert_eq!(opts.user, "SYSDBA");
        assert_eq!(opts.password, "SYSDBA@001");
        assert_eq!(opts.schema.as_deref(), Some("TEST"));
    }

    #[test]
    fn connect_options_accepts_tls_query() {
        let opts = ConnectOptions::from_url(&normalize_url(
            "dm://SYSDBA:pwd@127.0.0.1:5236?ssl_verify=false",
        ))
        .unwrap();
        assert!(!opts.tls_verify);
        assert_eq!(opts.port, 5236);
    }

    #[test]
    fn jdbc_style_url_is_cleaned() {
        let url = normalize_url(
            "dm://10.150.1.88:5234?schema=MEDILINK&useUnicode=true&characterEncoding=utf-8&useSSL=false",
        );
        let opts = ConnectOptions::from_url(&url).unwrap();
        assert_eq!(opts.host, "10.150.1.88");
        assert_eq!(opts.port, 5234);
        assert_eq!(opts.schema.as_deref(), Some("MEDILINK"));
        assert!(!opts.tls_verify);
    }
}
