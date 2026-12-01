//! 能力钩子。
//!
//! 清单里五个能力都是 `hook`：宿主每次 `tools/call` 起一次
//! `wireguard.exe hook <能力>`，arguments 从 stdin 读到 EOF，stdout 原文就是这次
//! 调用的结果。所以钩子必须短命：只改状态（settings / peers.tsv），需要重建隧道
//! 就回 `{"restart":true}` 让页面调宿主的 restart，绝不在这里起进程或杀进程。
//!
//! 失败时错误文本要写到 stdout（宿主会把它当成本次调用的错误文本给页面），
//! stderr 也留一份 —— 那部分进 `<logs>/wireguard.log`。

use std::io::Read;

use serde_json::{json, Value};

use crate::keys;
use crate::paths::Paths;
use crate::peers::{self, Peer};
use crate::settings::{self, Draft, Settings};
use crate::tunnel;

/// 钩子入口：返回要写到 stdout 的文本，Err 里是错误文本。
pub fn call(paths: &Paths, name: &str) -> Result<String, String> {
    let arguments = read_arguments()?;
    match name {
        "state" => state(paths),
        "save_settings" => save_settings(paths, &arguments),
        "add_peer" => add_peer(paths, &arguments),
        "remove_peer" => remove_peer(paths, &arguments),
        "peer_config" => peer_config(paths, &arguments),
        other => Err(format!("unknown tool: {other}")),
    }
}

/// arguments 是 stdin 的全部内容（写完就关），不是命令行参数。
fn read_arguments() -> Result<Value, String> {
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| format!("读不了 stdin 里的 arguments：{e}"))?;
    if raw.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str(&raw).map_err(|e| format!("arguments 不是合法 JSON：{e}"))
}

fn state(paths: &Paths) -> Result<String, String> {
    let settings = settings::load(paths)?;
    let peers = peers::read(&paths.peers())?;
    let public_key = keys::read_server_public(paths)?.unwrap_or_default();
    Ok(json!({
        "settings": settings_json(&settings),
        "server_public_key": public_key,
        "peers": peers_json(&peers),
        "status": status_json(paths, &settings),
    })
    .to_string())
}

/// 字段名照抄 wireguardd.sh 的 settings_json（页面对这几个键名发请求）。
fn settings_json(settings: &Settings) -> Value {
    json!({
        "lan_interface": &settings.lan_if,
        "port": settings.port,
        "network": &settings.net,
        "address": &settings.addr,
        "mtu": settings.mtu,
        "table": settings.table,
        "endpoint": &settings.endpoint,
        "dns": &settings.dns,
        "allowed_ips": &settings.allowed_ips,
        "keepalive": settings.keepalive,
    })
}

fn peers_json(peers: &[Peer]) -> Value {
    Value::Array(peers.iter().map(peer_json).collect())
}

/// 注意不含 private_key：页面只需要展示和删 peer，客户端私钥只在 peer_config
/// 和 add_peer 的返回里出现（和 shell 版的 peers_json 一致）。
fn peer_json(peer: &Peer) -> Value {
    json!({
        "id": peer.id,
        "name": &peer.name,
        "address": &peer.addr,
        "public_key": &peer.public_key,
        "created": &peer.created,
    })
}

fn status_json(paths: &Paths, settings: &Settings) -> Value {
    // Windows 上适配器随 gotatun 进程存在，「进程在」就是「接口在」。
    let up = tunnel::gotatun_alive(paths);
    let active = if up {
        tunnel::active_peers().unwrap_or(0)
    } else {
        0
    };
    json!({
        "interface_up": up,
        "impl": tunnel::implementation(paths),
        "guardian": guardian_running(paths),
        "active_peers": active,
        "listen_port": settings.port,
    })
}

fn guardian_running(paths: &Paths) -> bool {
    let Some(pid) = tunnel::read_pid(&paths.guardian_pid()) else {
        return false;
    };
    if !tunnel::process_running(pid, &crate::paths::image_name()) {
        return false;
    }
    beat_is_fresh(&paths.guardian_beat(), std::time::SystemTime::now())
}

/// 看守每 5 秒写一次心跳；三个 tick 没动就按「在跑但卡住」处理，而不是只看 pid。
const GUARDIAN_BEAT_FRESH: std::time::Duration = std::time::Duration::from_secs(15);

fn beat_is_fresh(beat: &std::path::Path, now: std::time::SystemTime) -> bool {
    let Ok(modified) = std::fs::metadata(beat).and_then(|meta| meta.modified()) else {
        return false;
    };
    // 时间倒退（时钟校正）时把未来的 mtime 当成刚写过，不要误报成卡住。
    now.duration_since(modified)
        .map(|age| age <= GUARDIAN_BEAT_FRESH)
        .unwrap_or(true)
}

fn save_settings(paths: &Paths, args: &Value) -> Result<String, String> {
    let old = settings::load(paths)?;
    let mut draft = Draft::from_json(args);
    draft.normalize();
    settings::check_settings(&draft)?;
    let new = draft.to_settings(&old)?;

    // peer 地址是按旧网段分配的：改网段会让已有客户端的配置全部失效；服务端地址
    // 撞上某个 peer 的地址则会让那个客户端直接失联。
    let peers = peers::read(&paths.peers())?;
    if !peers.is_empty() {
        if old.net != new.net {
            return Err("已有 peer，不能改隧道网段；先删除 peer 再改".to_string());
        }
        if old.addr != new.addr && peers.iter().any(|peer| peer.addr == new.addr) {
            return Err(format!("服务端地址 {} 已被某个 peer 占用", new.addr));
        }
    }

    let restart = old.lan_if != new.lan_if
        || old.port != new.port
        || old.net != new.net
        || old.addr != new.addr
        || old.mtu != new.mtu;
    settings::write(paths, &new)?;
    // 只落盘，不重建：重建由页面调 ui.restartSelf()，宿主停整组 → start。
    Ok(json!({"ok": true, "restart": restart}).to_string())
}

fn add_peer(paths: &Paths, args: &Value) -> Result<String, String> {
    let settings = settings::load(paths)?;
    if settings.endpoint.is_empty() {
        return Err("先在设置页填写并保存“客户端连接地址”".to_string());
    }
    keys::ensure_server_keys(paths)?;
    peers::ensure_file(&paths.peers())?;
    let mut list = peers::read(&paths.peers())?;
    let addr = peers::next_host_addr(&settings.net, &settings.addr, &list)
        .ok_or_else(|| "隧道地址已用完（只支持 /24），先删除不用的 peer".to_string())?;

    let private = keys::generate_private()?;
    let public = keys::public_key(&private);
    let peer = Peer {
        id: peers::next_id(&list),
        name: peer_name(args),
        addr,
        public_key: keys::encode(&public),
        private_key: keys::encode(&private),
        created: crate::unix_now().to_string(),
    };
    list.push(peer.clone());
    peers::write(&paths.peers(), &list)?;

    // 尽力即时应用：钩子不能保证隧道在跑（看守可能还没起来）。管道不在只记日志，
    // 下次 up / 每 30 秒的重放会把 peers.tsv 全量推一遍。
    if let Err(e) = tunnel::apply_peer(&peer.public_key, &peer.addr) {
        crate::log(&format!(
            "peer {} 暂时应用不上（隧道没在跑？）：{e}",
            peer.name
        ));
    }

    let server_public = keys::read_server_public(paths)?.unwrap_or_default();
    let config = render_peer_config(&settings, &server_public, &peer)
        .map_err(|_| "peer 已保存，但生成配置失败（检查设置里的连接地址）".to_string())?;
    Ok(json!({"ok": true, "peer": peer_json(&peer), "config": config}).to_string())
}

fn remove_peer(paths: &Paths, args: &Value) -> Result<String, String> {
    let raw = raw_id(args, "peer_id").ok_or_else(|| "缺少 peer_id".to_string())?;
    let mut list = peers::read(&paths.peers())?;
    let index = list
        .iter()
        .position(|peer| peer.id.to_string() == raw)
        .ok_or_else(|| format!("找不到 peer {raw}"))?;
    let peer = list.remove(index);
    if let Err(e) = tunnel::remove_peer(&peer.public_key) {
        crate::log(&format!("从 UAPI 删 peer {} 失败：{e}", peer.name));
    }
    peers::write(&paths.peers(), &list)?;
    Ok(json!({"ok": true, "id": peer.id}).to_string())
}

fn peer_config(paths: &Paths, args: &Value) -> Result<String, String> {
    let settings = settings::load(paths)?;
    let raw = raw_id(args, "peer_id").ok_or_else(|| "缺少 peer_id".to_string())?;
    let list = peers::read(&paths.peers())?;
    let peer = list
        .iter()
        .find(|peer| peer.id.to_string() == raw)
        .ok_or_else(|| format!("找不到 peer {raw}"))?;
    let server_public = keys::read_server_public(paths)?.unwrap_or_default();
    render_peer_config(&settings, &server_public, peer)
}

/// peer_id 既可能是 JSON 数字（页面默认）也可能是字符串（手搓请求）。
fn raw_id(args: &Value, key: &str) -> Option<String> {
    match args.get(key)? {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        }
        _ => None,
    }
}

/// 名字进 TSV，制表符/换行会把一行拆成两行；截到 64 个字符（不是字节，
/// 免得把中文切一半）。
fn peer_name(args: &Value) -> String {
    let raw = args.get("peer_name").and_then(Value::as_str).unwrap_or("");
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "peer".to_string()
    } else {
        cleaned
    }
}

/// 客户端 wg 配置，格式照抄 shell 的 peer_config()。
fn render_peer_config(
    settings: &Settings,
    server_public: &str,
    peer: &Peer,
) -> Result<String, String> {
    if peer.private_key.is_empty() {
        return Err(format!("peer {} 没有客户端私钥，无法生成配置", peer.name));
    }
    if settings.endpoint.is_empty() {
        return Err("先在设置页填写“客户端连接地址”".to_string());
    }
    if server_public.is_empty() {
        return Err("服务端公钥还没生成".to_string());
    }
    let mut out = String::new();
    out.push_str("[Interface]\n");
    out.push_str(&format!("PrivateKey = {}\n", peer.private_key));
    out.push_str(&format!("Address = {}/32\n", peer.addr));
    out.push_str(&format!("MTU = {}\n", settings.mtu));
    if !settings.dns.is_empty() {
        out.push_str(&format!("DNS = {}\n", settings.dns));
    }
    out.push_str("\n[Peer]\n");
    out.push_str(&format!("PublicKey = {server_public}\n"));
    out.push_str(&format!("Endpoint = {}\n", endpoint_with_port(settings)));
    out.push_str(&format!("AllowedIPs = {}\n", settings.allowed_ips));
    out.push_str(&format!("PersistentKeepalive = {}\n", settings.keepalive));
    Ok(out)
}

/// 连接地址已经带端口（IPv4:port 或 [v6]:port）就原样用，否则补上设置里的端口。
fn endpoint_with_port(settings: &Settings) -> String {
    if settings.endpoint.contains(':') {
        settings.endpoint.clone()
    } else {
        format!("{}:{}", settings.endpoint, settings.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            endpoint: "vpn.example.com".to_string(),
            dns: String::new(),
            ..Settings::default()
        }
    }

    fn peer() -> Peer {
        Peer {
            id: 2,
            name: "手机".to_string(),
            addr: "10.99.0.2".to_string(),
            public_key: "client-pub".to_string(),
            private_key: "client-priv".to_string(),
            created: "1700000000".to_string(),
        }
    }

    #[test]
    fn client_config_matches_the_shell_layout() {
        let mut settings = settings();
        settings.dns = "1.1.1.1,8.8.8.8".to_string();
        let text = render_peer_config(&settings, "server-pub", &peer()).unwrap();
        let expected = "[Interface]\n\
                        PrivateKey = client-priv\n\
                        Address = 10.99.0.2/32\n\
                        MTU = 1420\n\
                        DNS = 1.1.1.1,8.8.8.8\n\
                        \n\
                        [Peer]\n\
                        PublicKey = server-pub\n\
                        Endpoint = vpn.example.com:51820\n\
                        AllowedIPs = 0.0.0.0/0,::/0\n\
                        PersistentKeepalive = 25\n";
        assert_eq!(text, expected);
    }

    #[test]
    fn client_config_omits_empty_dns_and_keeps_explicit_port() {
        let mut settings = settings();
        settings.endpoint = "vpn.example.com:51900".to_string();
        settings.allowed_ips = "10.0.0.0/8".to_string();
        settings.keepalive = 0;
        let text = render_peer_config(&settings, "server-pub", &peer()).unwrap();
        assert!(!text.contains("DNS = "));
        assert!(text.contains("Endpoint = vpn.example.com:51900\n"));
        assert!(text.contains("AllowedIPs = 10.0.0.0/8\n"));
        assert!(text.contains("PersistentKeepalive = 0\n"));
    }

    #[test]
    fn client_config_refuses_incomplete_state() {
        let no_private = Peer {
            private_key: String::new(),
            ..peer()
        };
        assert!(render_peer_config(&settings(), "server-pub", &no_private)
            .unwrap_err()
            .contains("没有客户端私钥"));

        let no_endpoint = Settings {
            endpoint: String::new(),
            ..settings()
        };
        assert!(render_peer_config(&no_endpoint, "server-pub", &peer()).is_err());

        assert!(render_peer_config(&settings(), "", &peer())
            .unwrap_err()
            .contains("服务端公钥"));
    }

    #[test]
    fn ipv6_endpoint_is_not_double_suffixed() {
        let mut settings = settings();
        settings.endpoint = "[2001:db8::1]:51900".to_string();
        assert_eq!(endpoint_with_port(&settings), "[2001:db8::1]:51900");
        settings.endpoint = "vpn.example.com".to_string();
        assert_eq!(endpoint_with_port(&settings), "vpn.example.com:51820");
    }

    #[test]
    fn peer_name_is_sanitized_like_the_shell_version() {
        assert_eq!(peer_name(&json!({"peer_name": "  手机  "})), "  手机  ");
        assert_eq!(peer_name(&json!({"peer_name": "a\tb\nc"})), "abc");
        assert_eq!(peer_name(&json!({})), "peer");
        assert_eq!(peer_name(&json!({"peer_name": ""})), "peer");
        let long = "x".repeat(80);
        assert_eq!(peer_name(&json!({"peer_name": long})).chars().count(), 64);
        let chinese = "汉".repeat(80);
        assert_eq!(peer_name(&json!({"peer_name": chinese})).chars().count(), 64);
    }

    #[test]
    fn peer_json_hides_the_private_key() {
        let value = peer_json(&peer());
        assert_eq!(value["id"], 2);
        assert_eq!(value["name"], "手机");
        assert_eq!(value["address"], "10.99.0.2");
        assert_eq!(value["public_key"], "client-pub");
        assert_eq!(value["created"], "1700000000");
        assert!(
            value.get("private_key").is_none(),
            "state 里不能带客户端私钥"
        );
    }

    #[test]
    fn settings_json_uses_the_shell_field_names() {
        let value = settings_json(&settings());
        assert_eq!(value["lan_interface"], "auto");
        assert_eq!(value["port"], 51820);
        assert_eq!(value["network"], "10.99.0.0/24");
        assert_eq!(value["address"], "10.99.0.1");
        assert_eq!(value["mtu"], 1420);
        assert_eq!(value["table"], 200);
        assert_eq!(value["endpoint"], "vpn.example.com");
        assert_eq!(value["dns"], "");
        assert_eq!(value["allowed_ips"], "0.0.0.0/0,::/0");
        assert_eq!(value["keepalive"], 25);
    }

    #[test]
    fn a_stalled_guardian_is_not_reported_as_running() {
        let beat = std::env::temp_dir().join(format!("wg-beat-{}", std::process::id()));
        std::fs::write(&beat, b"1").expect("beat");
        let modified = std::fs::metadata(&beat)
            .and_then(|meta| meta.modified())
            .expect("mtime");

        assert!(beat_is_fresh(
            &beat,
            modified + std::time::Duration::from_secs(5)
        ));
        assert!(!beat_is_fresh(
            &beat,
            modified + std::time::Duration::from_secs(16)
        ));
        assert!(beat_is_fresh(&beat, modified), "clock skew is not a stall");
        assert!(!beat_is_fresh(
            &std::env::temp_dir().join("wg-beat-does-not-exist"),
            modified
        ));

        let _ = std::fs::remove_file(&beat);
    }
}
