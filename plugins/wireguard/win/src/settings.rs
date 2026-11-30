//! data/settings 的解析、序列化与校验。
//!
//! 文件格式必须和 shell 版逐字兼容：一行一个 `KEY=值`，可以被 `sh` source。
//! Windows 这侧没有 sh，但 settings 是两种入口共用的状态（页面写它、看守读它），
//! 格式一改另一侧就瞎了，所以键名、顺序、默认值都照抄 `wireguard-lib.sh` 的
//! `settings_defaults()` / `write_settings()`。
//!
//! 类型化的 [`Settings`] 只装「能用」的值，供运行时使用；页面提交的原文另用
//! [`Draft`] 保存，因为 `check_settings` 要按 shell 版的规则逐条拒掉非法输入
//! （包括「端口是个字符串」这种只有看原文才判得了的情况）。

use std::fs;

use serde_json::Value;

use crate::paths::Paths;

pub const DEFAULT_ALLOWED_IPS: &str = "0.0.0.0/0,::/0";

/// 一次隧道配置。端口/MTU/表号/keepalive 是数字：Windows 这侧要把它们塞进
/// netsh 和 UAPI，字符串只会让错误来得更晚。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub lan_if: String,
    pub port: u16,
    pub net: String,
    pub addr: String,
    pub mtu: u32,
    pub table: u32,
    pub endpoint: String,
    pub dns: String,
    pub allowed_ips: String,
    pub keepalive: u16,
    pub wg_impl: String,
    pub lan_fix: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lan_if: "auto".to_string(),
            port: 51820,
            net: "10.99.0.0/24".to_string(),
            addr: "10.99.0.1".to_string(),
            mtu: 1420,
            table: 200,
            endpoint: String::new(),
            dns: String::new(),
            allowed_ips: DEFAULT_ALLOWED_IPS.to_string(),
            keepalive: 25,
            wg_impl: "auto".to_string(),
            lan_fix: "auto".to_string(),
        }
    }
}

/// 读设置；settings 不存在时按 1.0 的规矩先读一次 `<插件目录>/config` 做迁移，
/// 然后把结果落盘。之后每次调用都只读 settings。
pub fn load(paths: &Paths) -> Result<Settings, String> {
    let path = paths.settings();
    if path.is_file() {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("读不了设置 {}：{e}", path.display()))?;
        let mut settings = Settings::default();
        settings.apply(&text);
        settings.normalize();
        return Ok(settings);
    }

    let mut settings = Settings::default();
    // 1.0 只有这一份配置，格式相同；只在还没有 settings 时读一次。
    let config = paths.config();
    if config.is_file() {
        let text = fs::read_to_string(&config)
            .map_err(|e| format!("读不了旧配置 {}：{e}", config.display()))?;
        settings.apply(&text);
        crate::log(&format!(
            "迁移 1.0 的配置 {} 到 {}",
            config.display(),
            path.display()
        ));
    }
    settings.normalize();
    write(paths, &settings)?;
    Ok(settings)
}

impl Settings {
    /// 把一份 `KEY=值` 文本叠到当前值上。只认 WG_ 开头的那十二个键，别的行
    /// （注释、空行、旧版本留下的键）一律忽略 —— shell 版是直接 source，多余
    /// 的行不会影响变量，这里效果一样。
    pub fn apply(&mut self, text: &str) {
        for (key, value) in assignments(text) {
            match key.as_str() {
                "WG_LAN_IF" => self.lan_if = value,
                "WG_PORT" => self.port = number_or("WG_PORT", &value, self.port),
                "WG_NET" => self.net = value,
                "WG_ADDR" => self.addr = value,
                "WG_MTU" => self.mtu = number_or("WG_MTU", &value, self.mtu),
                "WG_TABLE" => self.table = number_or("WG_TABLE", &value, self.table),
                "WG_ENDPOINT" => self.endpoint = value,
                "WG_DNS" => self.dns = value,
                "WG_ALLOWED_IPS" => self.allowed_ips = value,
                "WG_KEEPALIVE" => self.keepalive = number_or("WG_KEEPALIVE", &value, self.keepalive),
                "WG_IMPL" => self.wg_impl = value,
                "WG_LAN_FIX" => self.lan_fix = value,
                _ => {}
            }
        }
    }

    /// 和 load_settings 一样的归一化：网段补 /24，非法枚举值退回默认。
    pub fn normalize(&mut self) {
        if !self.net.contains('/') {
            self.net.push_str("/24");
        }
        if !matches!(self.wg_impl.as_str(), "auto" | "kernel" | "userspace") {
            self.wg_impl = "auto".to_string();
        }
        if !matches!(self.lan_fix.as_str(), "auto" | "on" | "off") {
            self.lan_fix = "auto".to_string();
        }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("WG_LAN_IF={}\n", self.lan_if));
        out.push_str(&format!("WG_PORT={}\n", self.port));
        out.push_str(&format!("WG_NET={}\n", self.net));
        out.push_str(&format!("WG_ADDR={}\n", self.addr));
        out.push_str(&format!("WG_MTU={}\n", self.mtu));
        out.push_str(&format!("WG_TABLE={}\n", self.table));
        out.push_str(&format!("WG_ENDPOINT={}\n", self.endpoint));
        out.push_str(&format!("WG_DNS={}\n", self.dns));
        out.push_str(&format!("WG_ALLOWED_IPS={}\n", self.allowed_ips));
        out.push_str(&format!("WG_KEEPALIVE={}\n", self.keepalive));
        out.push_str(&format!("WG_IMPL={}\n", self.wg_impl));
        out.push_str(&format!("WG_LAN_FIX={}\n", self.lan_fix));
        out
    }
}

/// 原子落盘：先写同目录的临时文件再改名。settings 被页面和看守同时访问，
/// 半截文件会让下一次读取把端口读成空。
pub fn write(paths: &Paths, settings: &Settings) -> Result<(), String> {
    paths.ensure_data_dir()?;
    let path = paths.settings();
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, settings.serialize()).map_err(|e| format!("写不了 {}：{e}", tmp.display()))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("替换不了 {}：{e}", path.display())
    })
}

/// 页面提交的原文。字段全用 String 是有意的：`check_settings` 的每条拒绝
/// 分支都要能看见「用户到底填了什么」，先转成数字就没法区分 `1e3`、`51820x`
/// 和空串了。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub lan_if: String,
    pub port: String,
    pub net: String,
    pub addr: String,
    pub mtu: String,
    pub table: String,
    pub endpoint: String,
    pub dns: String,
    pub allowed_ips: String,
    pub keepalive: String,
}

impl Draft {
    /// 对应 shell 里的 svcd_field / svcd_raw_field：字符串取原文，数字取字面量，
    /// 缺字段当空串（然后被 check_settings 拒掉）。
    pub fn from_json(args: &Value) -> Self {
        let field = |key: &str| args.get(key).map(text_of).unwrap_or_default();
        Self {
            lan_if: field("lan_interface"),
            port: field("port"),
            net: field("network"),
            addr: field("address"),
            mtu: field("mtu"),
            table: field("table"),
            endpoint: field("endpoint"),
            dns: field("dns"),
            allowed_ips: field("allowed_ips"),
            keepalive: field("keepalive"),
        }
    }

    /// save_settings 在 check_settings 之前做的两步归一化。
    pub fn normalize(&mut self) {
        if !self.net.contains('/') && !self.net.is_empty() {
            self.net.push_str("/24");
        }
        if self.allowed_ips.is_empty() {
            self.allowed_ips = DEFAULT_ALLOWED_IPS.to_string();
        }
    }

    /// `current` 只用来继承表单里没有的两项：WG_IMPL / WG_LAN_FIX 不在页面的
    /// inputSchema 里，保存设置不能把它们悄悄改回 auto。
    pub fn to_settings(&self, current: &Settings) -> Result<Settings, String> {
        Ok(Settings {
            lan_if: self.lan_if.clone(),
            port: parse_field("端口", &self.port)?,
            net: self.net.clone(),
            addr: self.addr.clone(),
            mtu: parse_field("MTU", &self.mtu)?,
            table: parse_field("路由表号", &self.table)?,
            endpoint: self.endpoint.clone(),
            dns: self.dns.clone(),
            allowed_ips: self.allowed_ips.clone(),
            keepalive: parse_field("PersistentKeepalive", &self.keepalive)?,
            wg_impl: current.wg_impl.clone(),
            lan_fix: current.lan_fix.clone(),
        })
    }
}

/// check_settings 的逐条移植（顺序和文案都照 wireguardd.sh 的 check_settings，
/// 页面直接把这段文字显示给用户）。
pub fn check_settings(draft: &Draft) -> Result<(), String> {
    if !is_interface(&draft.lan_if) {
        return Err(format!("LAN 接口不合法：{}", draft.lan_if));
    }
    if !is_uint_in(&draft.port, 1, 65535) {
        return Err(format!("端口不合法：{}", draft.port));
    }
    if !is_net24(&draft.net) {
        return Err(format!(
            "隧道网段目前只支持 /24（例如 10.99.0.0/24）：{}",
            draft.net
        ));
    }
    let Some(addr) = ipv4_octets(&draft.addr) else {
        return Err(format!("服务端隧道地址不合法：{}", draft.addr));
    };
    // is_net24 已经保证网段基址是合法 IPv4 且末位是 0。
    let net = ipv4_octets(draft.net.trim_end_matches("/24")).expect("is_net24 已校验过网段");
    if &addr[..3] != &net[..3] {
        return Err(format!(
            "服务端地址 {} 不在网段 {} 内",
            draft.addr, draft.net
        ));
    }
    if !(1..=254).contains(&addr[3]) {
        return Err(format!(
            "服务端地址不能是网络地址/广播地址：{}",
            draft.addr
        ));
    }
    if !is_uint_in(&draft.mtu, 576, 1500) {
        return Err(format!("MTU 不合法（576-1500）：{}", draft.mtu));
    }
    if !is_uint_in(&draft.table, 1, 65535) {
        return Err(format!("路由表号不合法：{}", draft.table));
    }
    if !is_uint_in(&draft.keepalive, 0, 65535) {
        return Err(format!(
            "PersistentKeepalive 不合法：{}",
            draft.keepalive
        ));
    }
    if !chars_match(&draft.endpoint, is_endpoint_char) {
        return Err(format!("客户端连接地址不合法：{}", draft.endpoint));
    }
    if !chars_match(&draft.dns, is_dns_char) {
        return Err(format!("DNS 不合法（逗号分隔的 IP）：{}", draft.dns));
    }
    if draft.allowed_ips.is_empty() || !chars_match(&draft.allowed_ips, is_allowed_ip_char) {
        return Err(format!(
            "AllowedIPs 不合法（逗号分隔的网段）：{}",
            draft.allowed_ips
        ));
    }
    Ok(())
}

fn parse_field<T>(name: &str, text: &str) -> Result<T, String>
where
    T: std::str::FromStr,
{
    text.trim()
        .parse::<T>()
        .map_err(|_| format!("{name} 不合法：{text}"))
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        other => other.to_string(),
    }
}

/// settings 是 shell 可 source 的文件，值允许被引号包住（`KEY="a b"`）。这里
/// 只去掉最外层成对的引号，不做任何转义解释 —— 写出来的永远是裸值。
fn assignments(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let mut key = key.trim();
        if let Some(rest) = key.strip_prefix("export ") {
            key = rest.trim();
        }
        out.push((key.to_string(), unquote(value)));
    }
    out
}

fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' || first == b'\'') && first == last {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

/// 数字字段的容错：settings 被手改坏时不该让整个页面打不开。坏值记一行日志、
/// 退回默认值；页面上的 save_settings 会按原文逐条校验，不会把坏值写回去。
fn number_or<T>(key: &str, value: &str, fallback: T) -> T
where
    T: std::str::FromStr + std::fmt::Display,
{
    match value.trim().parse::<T>() {
        Ok(parsed) => parsed,
        Err(_) => {
            crate::log(&format!(
                "设置项 {key}={value} 不是合法数字，沿用默认值 {fallback}"
            ));
            fallback
        }
    }
}

pub fn is_net24(text: &str) -> bool {
    let Some(base) = text.strip_suffix("/24") else {
        return false;
    };
    match ipv4_octets(base) {
        Some(octets) => octets[3] == 0,
        None => false,
    }
}

pub fn ipv4_octets(text: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        octets[i] = part.parse::<u8>().ok()?;
    }
    Some(octets)
}

/// 端口 / MTU / 表号 / keepalive 的判定：必须是纯十进制数字并落在区间里。
/// 不接受正负号、前后空白和十六进制 —— 这些进到 netsh 参数里都会被解释成
/// 别的东西。
fn is_uint_in(text: &str, low: u64, high: u64) -> bool {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match text.parse::<u64>() {
        Ok(number) => (low..=high).contains(&number),
        Err(_) => false,
    }
}

/// 接口名：和 shell 的 is_iface 一致，只允许字母数字和 `_.:-`，最长 15 个字符
/// （Windows 的适配器名上限就是 15，netsh 也按这个算）。
fn is_interface(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 15
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// 空串放行（这三个字段都允许留空/保持默认），非空时逐字符检查。
fn chars_match(text: &str, allowed: fn(char) -> bool) -> bool {
    text.chars().all(allowed)
}

fn is_endpoint_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '[' | ']' | '-')
}

fn is_dns_char(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, ':' | '.' | ',')
}

fn is_allowed_ip_char(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '/' | ',')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(overrides: &[(&str, &str)]) -> Draft {
        let mut draft = Draft {
            lan_if: "auto".to_string(),
            port: "51820".to_string(),
            net: "10.99.0.0/24".to_string(),
            addr: "10.99.0.1".to_string(),
            mtu: "1420".to_string(),
            table: "200".to_string(),
            endpoint: "vpn.example.com:51820".to_string(),
            dns: "1.1.1.1,8.8.8.8".to_string(),
            allowed_ips: "0.0.0.0/0,::/0".to_string(),
            keepalive: "25".to_string(),
        };
        for (key, value) in overrides {
            match *key {
                "lan_interface" => draft.lan_if = value.to_string(),
                "port" => draft.port = value.to_string(),
                "network" => draft.net = value.to_string(),
                "address" => draft.addr = value.to_string(),
                "mtu" => draft.mtu = value.to_string(),
                "table" => draft.table = value.to_string(),
                "endpoint" => draft.endpoint = value.to_string(),
                "dns" => draft.dns = value.to_string(),
                "allowed_ips" => draft.allowed_ips = value.to_string(),
                "keepalive" => draft.keepalive = value.to_string(),
                other => panic!("未知字段 {other}"),
            }
        }
        draft
    }

    #[test]
    fn defaults_match_the_shell_library() {
        let settings = Settings::default();
        assert_eq!(settings.lan_if, "auto");
        assert_eq!(settings.port, 51820);
        assert_eq!(settings.net, "10.99.0.0/24");
        assert_eq!(settings.addr, "10.99.0.1");
        assert_eq!(settings.mtu, 1420);
        assert_eq!(settings.table, 200);
        assert_eq!(settings.endpoint, "");
        assert_eq!(settings.dns, "");
        assert_eq!(settings.allowed_ips, "0.0.0.0/0,::/0");
        assert_eq!(settings.keepalive, 25);
        assert_eq!(settings.wg_impl, "auto");
        assert_eq!(settings.lan_fix, "auto");
    }

    #[test]
    fn serialized_file_looks_like_the_shell_one() {
        let expected = "WG_LAN_IF=auto\n\
                        WG_PORT=51820\n\
                        WG_NET=10.99.0.0/24\n\
                        WG_ADDR=10.99.0.1\n\
                        WG_MTU=1420\n\
                        WG_TABLE=200\n\
                        WG_ENDPOINT=\n\
                        WG_DNS=\n\
                        WG_ALLOWED_IPS=0.0.0.0/0,::/0\n\
                        WG_KEEPALIVE=25\n\
                        WG_IMPL=auto\n\
                        WG_LAN_FIX=auto\n";
        assert_eq!(Settings::default().serialize(), expected);
    }

    #[test]
    fn parse_handles_comments_blank_lines_crlf_and_unknown_keys() {
        let text = "# 手写的设置\r\n\
                    \r\n\
                    WG_PORT=51900\r\n\
                    WG_ENDPOINT=vpn.example.com:51900\r\n\
                    export WG_MTU=1280\r\n\
                    WG_LAN_FIX=off\r\n\
                    WG_SOMETHING_ELSE=whatever\r\n\
                    不是赋值语句\r\n";
        let mut settings = Settings::default();
        settings.apply(text);
        assert_eq!(settings.port, 51900);
        assert_eq!(settings.endpoint, "vpn.example.com:51900");
        assert_eq!(settings.mtu, 1280);
        assert_eq!(settings.lan_fix, "off");
        // 未知键不影响已知键
        assert_eq!(settings.table, 200);
    }

    #[test]
    fn parse_keeps_weird_values_verbatim() {
        let text = "WG_DNS=1.1.1.1, 8.8.8.8\n\
                    WG_ENDPOINT=\"[2001:db8::1]:51820\"\n\
                    WG_ALLOWED_IPS=10.0.0.0/8, 192.168.0.0/16\n\
                    WG_LAN_IF=以太网\n\
                    WG_NET=10.99.0.0\n";
        let mut settings = Settings::default();
        settings.apply(text);
        assert_eq!(settings.dns, "1.1.1.1, 8.8.8.8");
        assert_eq!(settings.endpoint, "[2001:db8::1]:51820");
        assert_eq!(settings.allowed_ips, "10.0.0.0/8, 192.168.0.0/16");
        assert_eq!(settings.lan_if, "以太网");
        settings.normalize();
        assert_eq!(settings.net, "10.99.0.0/24", "缺 /24 时补上");
    }

    #[test]
    fn normalize_appends_slash_24_once() {
        let mut settings = Settings {
            net: "10.99.0.0".to_string(),
            ..Settings::default()
        };
        settings.normalize();
        assert_eq!(settings.net, "10.99.0.0/24");
        settings.normalize();
        assert_eq!(settings.net, "10.99.0.0/24");
    }

    #[test]
    fn invalid_numbers_fall_back_to_defaults() {
        let mut settings = Settings::default();
        settings.apply("WG_PORT=abc\nWG_MTU=abc\nWG_KEEPALIVE=\n");
        assert_eq!(settings.port, 51820);
        assert_eq!(settings.mtu, 1420);
        assert_eq!(settings.keepalive, 25);
    }

    #[test]
    fn out_of_range_numbers_are_kept_but_save_settings_rejects_them() {
        // 读取只保证「能当数字用」，区间检查在 check_settings（和 shell 一致：
        // 手改坏的 settings 不会让进程起不来，但页面保存时必须被拒）。
        let mut settings = Settings::default();
        settings.apply("WG_MTU=9999
");
        assert_eq!(settings.mtu, 9999);
        let draft = draft(&[("mtu", "9999")]);
        assert!(check_settings(&draft).is_err());
    }

    #[test]
    fn round_trip_through_serialize_and_apply() {
        let settings = Settings {
            lan_if: "以太网".to_string(),
            port: 51900,
            net: "10.7.0.0/24".to_string(),
            addr: "10.7.0.1".to_string(),
            mtu: 1280,
            table: 100,
            endpoint: "[2001:db8::1]:51900".to_string(),
            dns: "1.1.1.1,8.8.8.8".to_string(),
            allowed_ips: "10.0.0.0/8,192.168.0.0/16".to_string(),
            keepalive: 0,
            wg_impl: "userspace".to_string(),
            lan_fix: "off".to_string(),
        };
        let text = settings.serialize();
        let mut parsed = Settings::default();
        parsed.apply(&text);
        assert_eq!(parsed, settings);
    }

    #[test]
    fn ipv4_and_net24_helpers() {
        assert_eq!(ipv4_octets("10.99.0.1"), Some([10, 99, 0, 1]));
        assert_eq!(ipv4_octets("10.99.0.256"), None);
        assert_eq!(ipv4_octets("10.99.0"), None);
        assert_eq!(ipv4_octets("10.99.0.1.2"), None);
        assert_eq!(ipv4_octets("10.99.0."), None);
        assert_eq!(ipv4_octets("a.b.c.d"), None);
        assert!(is_net24("10.99.0.0/24"));
        assert!(!is_net24("10.99.0.0/16"));
        // 末位是 0 就是合法 /24 网段；「和地址对不上」是 check_settings 的下一步。
        assert!(is_net24("10.99.1.0/24"));
        assert!(!is_net24("10.99.0.0"));
    }

    #[test]
    fn check_settings_accepts_the_default_draft() {
        let draft = draft(&[]);
        assert_eq!(check_settings(&draft), Ok(()));
    }

    #[test]
    fn check_settings_rejects_each_bad_field() {
        let cases: &[(&str, &str, &str)] = &[
            ("lan_interface", "", "LAN 接口不合法"),
            ("lan_interface", "bad interface", "LAN 接口不合法"),
            ("lan_interface", "this-name-is-way-too-long", "LAN 接口不合法"),
            ("port", "", "端口不合法"),
            ("port", "0", "端口不合法"),
            ("port", "65536", "端口不合法"),
            ("port", "abc", "端口不合法"),
            ("port", "-1", "端口不合法"),
            ("network", "10.99.0.0/16", "隧道网段目前只支持 /24"),
            ("network", "10.99.0.1/24", "隧道网段目前只支持 /24"),
            ("network", "10.99.0.256/24", "隧道网段目前只支持 /24"),
            ("address", "10.99.0", "服务端隧道地址不合法"),
            ("address", "10.99.0.256", "服务端隧道地址不合法"),
            ("address", "10.98.0.1", "不在网段"),
            // 末位是 0 就算合法 /24 网段（和 shell 的 is_net24 一样），和服务端地址
            // 对不上是在下一步被拒的。
            ("network", "10.99.1.0/24", "不在网段"),
            ("address", "10.99.0.0", "网络地址/广播地址"),
            ("address", "10.99.0.255", "网络地址/广播地址"),
            ("mtu", "575", "MTU 不合法"),
            ("mtu", "1501", "MTU 不合法"),
            ("table", "0", "路由表号不合法"),
            ("table", "65536", "路由表号不合法"),
            ("keepalive", "65536", "PersistentKeepalive 不合法"),
            ("keepalive", "x", "PersistentKeepalive 不合法"),
            ("endpoint", "vpn example.com", "客户端连接地址不合法"),
            ("endpoint", "vpn.example.com/24", "客户端连接地址不合法"),
            ("dns", "8.8.8.8;1.1.1.1", "DNS 不合法"),
            ("dns", "dns.example.com", "DNS 不合法"),
            ("allowed_ips", "", "AllowedIPs 不合法"),
            ("allowed_ips", "0.0.0.0/0 ::/0", "AllowedIPs 不合法"),
        ];
        for &(field, value, expected) in cases {
            let draft = draft(&[(field, value)]);
            let err = check_settings(&draft).expect_err(&format!("{field}={value} 应当被拒"));
            assert!(err.contains(expected), "{field}={value} 的报错是 {err:?}");
        }
    }

    #[test]
    fn check_settings_accepts_boundary_values() {
        for (field, value) in [
            ("port", "1"),
            ("port", "65535"),
            ("mtu", "576"),
            ("mtu", "1500"),
            ("table", "1"),
            ("table", "65535"),
            ("keepalive", "0"),
            ("keepalive", "65535"),
            ("address", "10.99.0.254"),
            ("endpoint", ""),
            ("dns", ""),
            ("endpoint", "[2001:db8::1]:51820"),
        ] {
            let draft = draft(&[(field, value)]);
            assert_eq!(
                check_settings(&draft),
                Ok(()),
                "{field}={value} 应当通过"
            );
        }
    }

    #[test]
    fn draft_normalizes_network_and_allowed_ips() {
        let mut draft = draft(&[("network", "10.5.0.0"), ("allowed_ips", "")]);
        draft.normalize();
        assert_eq!(draft.net, "10.5.0.0/24");
        assert_eq!(draft.allowed_ips, "0.0.0.0/0,::/0");
    }

    #[test]
    fn draft_from_json_mirrors_raw_fields() {
        let args = serde_json::json!({
            "lan_interface": "auto",
            "port": 51820,
            "network": "10.99.0.0/24",
            "address": "10.99.0.1",
            "mtu": 1420,
            "table": 200,
            "endpoint": "vpn.example.com",
            "dns": "",
            "allowed_ips": "0.0.0.0/0",
            "keepalive": 25
        });
        let draft = Draft::from_json(&args);
        assert_eq!(draft.port, "51820");
        assert_eq!(draft.mtu, "1420");
        assert_eq!(draft.endpoint, "vpn.example.com");

        let missing = Draft::from_json(&serde_json::json!({}));
        assert_eq!(missing, Draft::default());

        // 字符串形式的端口保留原文，交给 check_settings 去拒。
        let stringy = Draft::from_json(&serde_json::json!({"port": "51820x"}));
        assert_eq!(stringy.port, "51820x");
    }
}
