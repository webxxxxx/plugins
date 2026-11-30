//! gotatun 的 UAPI：Windows 命名管道上的 WireGuard 配置协议。
//!
//! 协议是文本的：一次请求写若干 `key=value` 行，一个空行结束；响应也是若干行，
//! 同样以空行结束，失败时有一行 `errno=<非 0>`。管道路径由 gotatun 决定
//! （`UapiServer::default_named_pipe`）：
//!
//! ```text
//! \\.\pipe\ProtectedPrefix\Administrators\WireGuard\<接口名>
//! ```
//!
//! 本模块只拼文本、判响应；真正的收发在 [`send`] 里。

use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

pub const INTERFACE: &str = "wg0";

/// `get=1` 加一个空行：gotatun 的解析器要求首行是 `get=1`，空行才是这次请求
/// 的结束标记（见 vendor 里 uapi 的 run_uapi_protocol）。
pub const GET_REQUEST: &str = "get=1\n\n";

/// 一次收发的上限。命名管道的 ReadFile 没有超时参数，卡住时只能靠外层放弃；
/// 钩子有宿主给的超时，这里再短一点，别把整次 tools/call 拖死。
const IO_TIMEOUT: Duration = Duration::from_secs(10);

pub fn pipe_path(interface: &str) -> String {
    format!(r"\\.\pipe\ProtectedPrefix\Administrators\WireGuard\{interface}")
}

/// 拼一整份 `set=1` 请求：私钥、监听端口、全部 peer。
///
/// `replace_peers=true` 只在首次配置/重放时给：它让 gotatun 先清空对端列表，
/// 这样重放是幂等的（不会每 30 秒叠一份 allowed_ip）。注意 gotatun 的
/// `parse_bool` 只认字面量 `true`，wg 自家协议里的 `replace_peers=1` 在这里会被
/// 当成非法值，整条请求被拒。
pub fn build_set_request(
    private_key_hex: &str,
    listen_port: u16,
    replace_peers: bool,
    peers: &[(String, String)],
) -> String {
    let mut out = String::from("set=1\n");
    if replace_peers {
        out.push_str("replace_peers=true\n");
    }
    out.push_str(&format!("private_key={private_key_hex}\n"));
    out.push_str(&format!("listen_port={listen_port}\n"));
    for (addr, public_key_hex) in peers {
        // 每个 peer 一个 /32：服务端只接受这个客户端自己的隧道地址。
        out.push_str(&format!("public_key={public_key_hex}\n"));
        out.push_str(&format!("allowed_ip={addr}/32\n"));
    }
    out.push('\n');
    out
}

/// 单个 peer 的增量配置（add_peer 立即生效用）。不带 replace_peers，不动别的 peer。
pub fn build_add_peer_request(public_key_hex: &str, addr: &str) -> String {
    format!("set=1\npublic_key={public_key_hex}\nallowed_ip={addr}/32\n\n")
}

/// 删一个 peer：`remove=true` 同样是 gotatun 的布尔字面量。
pub fn build_remove_peer_request(public_key_hex: &str) -> String {
    format!("set=1\npublic_key={public_key_hex}\nremove=true\n\n")
}

/// 数 `get=1` 响应里的对端个数。响应里每个 peer 都有一行 `public_key=`。
pub fn count_peers(lines: &[String]) -> usize {
    lines
        .iter()
        .filter(|line| line.starts_with("public_key="))
        .count()
}

/// 响应里只要有一行非 0 的 `errno=` 就算失败。errno 值本身留给日志。
pub fn check_response(lines: &[String]) -> Result<(), String> {
    for line in lines {
        if let Some(value) = line.strip_prefix("errno=") {
            let errno = value.trim().parse::<i64>().unwrap_or(-1);
            if errno != 0 {
                return Err(format!("UAPI 返回 errno={errno}"));
            }
        }
    }
    Ok(())
}

/// 发一次请求并读回响应（已校验 errno）。
#[cfg(windows)]
pub fn send(pipe: &str, request: &str) -> Result<Vec<String>, String> {
    let path = pipe.to_string();
    // 超时分支要用它拼错误文本，但管道名本身会被移进线程，先复制一份。
    let label = path.clone();
    let request = request.to_string();
    let (sender, receiver) = std::sync::mpsc::channel();
    // 把整轮收发丢进线程，主线程只管等：ReadFile 在命名管道上没有超时参数，
    // 直接读有可能永远挂着。超时后线程会卡在 read 上，但它是一次性线程，
    // 不占锁，也不影响守卫进程的下一轮。
    std::thread::spawn(move || {
        let _ = sender.send(roundtrip(&path, &request));
    });
    match receiver.recv_timeout(IO_TIMEOUT) {
        Ok(result) => result,
        Err(_) => Err(format!(
            "UAPI 管道 {} 秒内没有响应（{}）",
            IO_TIMEOUT.as_secs(),
            label
        )),
    }
}

#[cfg(windows)]
fn roundtrip(pipe: &str, request: &str) -> Result<Vec<String>, String> {
    // 命名管道可以直接当文件打开；OpenOptions 的读写两面都要，gotatun 那边是
    // 同一个句柄上先读请求再写响应。
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)
        .map_err(|e| format!("连不上 UAPI 管道 {pipe}：{e}"))?;
    // `Write` 对 `&File` 也有实现：同一个句柄先写后读，不复制句柄。
    let mut writer = &file;
    writer
        .write_all(request.as_bytes())
        .and_then(|()| writer.flush())
        .map_err(|e| format!("写不进 UAPI 管道 {pipe}：{e}"))?;

    let mut reader = BufReader::new(file);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|e| format!("读不了 UAPI 管道 {pipe} 的响应：{e}"))?;
        if read == 0 {
            // 对端直接关管道：把已经读到的当完整响应处理，空响应由 errno 缺失
            // 之外的上层判断（这里不做额外要求）。
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    check_response(&lines)?;
    Ok(lines)
}

/// 管道能不能连上（用来等 gotatun 起来）。连上就立刻关掉，不发请求。
#[cfg(windows)]
pub fn probe(pipe: &str) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_key() -> String {
        "ab".repeat(32)
    }

    #[test]
    fn pipe_path_matches_gotatun() {
        assert_eq!(
            pipe_path("wg0"),
            r"\\.\pipe\ProtectedPrefix\Administrators\WireGuard\wg0"
        );
    }

    #[test]
    fn set_request_layout() {
        let peers = vec![
            ("10.99.0.2".to_string(), hex_key()),
            ("10.99.0.3".to_string(), "cd".repeat(32)),
        ];
        let request = build_set_request(&hex_key(), 51820, true, &peers);
        let expected = format!(
            "set=1\n\
             replace_peers=true\n\
             private_key={key}\n\
             listen_port=51820\n\
             public_key={key}\n\
             allowed_ip=10.99.0.2/32\n\
             public_key={other}\n\
             allowed_ip=10.99.0.3/32\n\
             \n",
            key = hex_key(),
            other = "cd".repeat(32)
        );
        assert_eq!(request, expected);
        assert!(request.ends_with("\n\n"), "请求必须以空行结束");
    }

    #[test]
    fn set_request_without_replace_or_peers() {
        let request = build_set_request(&hex_key(), 51820, false, &[]);
        assert_eq!(
            request,
            format!("set=1\nprivate_key={}\nlisten_port=51820\n\n", hex_key())
        );
        assert!(!request.contains("replace_peers"));
    }

    #[test]
    fn add_and_remove_requests() {
        assert_eq!(
            build_add_peer_request(&hex_key(), "10.99.0.9"),
            format!("set=1\npublic_key={}\nallowed_ip=10.99.0.9/32\n\n", hex_key())
        );
        assert_eq!(
            build_remove_peer_request(&hex_key()),
            format!("set=1\npublic_key={}\nremove=true\n\n", hex_key())
        );
    }

    #[test]
    fn response_errno_is_enforced() {
        let ok = vec!["errno=0".to_string()];
        assert_eq!(check_response(&ok), Ok(()));
        let bad = vec!["errno=22".to_string()];
        assert!(check_response(&bad).unwrap_err().contains("errno=22"));
        let garbage = vec!["errno=?".to_string()];
        assert!(check_response(&garbage).is_err());
    }

    #[test]
    fn count_peers_counts_public_key_lines() {
        let response = vec![
            "private_key=aa".to_string(),
            "listen_port=51820".to_string(),
            "public_key=bb".to_string(),
            "allowed_ip=10.99.0.2/32".to_string(),
            "public_key=cc".to_string(),
            "allowed_ip=10.99.0.3/32".to_string(),
            "errno=0".to_string(),
        ];
        assert_eq!(count_peers(&response), 2);
        assert_eq!(count_peers(&[]), 0);
    }
}
