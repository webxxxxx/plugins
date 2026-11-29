//! meow 插件的配置层：把我们自己的 `config` 渲染成 meow 真正启动的那一份。
//!
//! Linux / Windows 共用这一份实现。以前这件事写两遍（`meow.sh` 里一套、`meow.ps1` 里
//! 再抄一套），改一处就得改两处，还容易只改一边。
//!
//! ```text
//! meow-cfg render --config <plugins_root/config> --runtime <plugins_root/data/config.yaml> \
//!                 --data <plugins_root/data>
//! ```
//!
//! 做三件事：
//!
//! 1. 把 `config` 里的 `@DATA@` / `%DATA%` 换成真实的数据目录路径。**只有运行时那份**
//!    换——我们自己的 `config` 保持可搬，占位符留着是正常状态。
//! 2. 把上一份运行时配置里**订阅生成的**几块（`proxies` / `proxy-groups` / `rules` /
//!    `subscriptions`）原样搬进来。面板上加 / 刷新 / 删订阅时 meow 重写的是运行时那份，
//!    我们自己的 `config` 一个字不动；下一次启动再从这里合回去。
//!    搬 `subscriptions` 是必须的：那是订阅列表本身（name / url / interval），丢了
//!    重启之后面板里连订阅都看不见，刷新更无从谈起。
//! 3. 内容没变就不落盘。meow 每保存一次运行时配置（订阅刷新每 60 秒一次），下一次
//!    启动不该跟着抖。
//!
//! 判断「有没有订阅内容」看的是键在不在，而不是有没有值：订阅删干净之后 meow 写的是
//! `proxies: []`，那是「确实没有节点了」，不能从 `config` 里把旧的又搬回来。反过来
//! `null` / `~` / `{}` 是 meow 对「这个段没设过」的序列化，当它没写——这时候 `config`
//! 里自己写的那份照用（老布局的配置就是把自己贴的节点写在 config 里的）。

use std::env;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

/// 订阅生成、只活在运行时配置里的几块。顺序固定：渲染幂等，位置不该抖。
const MANAGED: [&str; 4] = ["proxies", "proxy-groups", "rules", "subscriptions"];

/// 我们自己的「排在前面的规则」。订阅生成的是 `rules`，整块归它；但有些本地规则必须排在
/// 订阅那几千条之前（典型：`SUB-RULE,cn-direct`，让 `sub-rules` 里的 CN 直连先命中）。
/// 写在这里，渲染时并进 `rules:` 的头部，meow 只看到合并后的 `rules`。
const PRE_RULES: &str = "pre-rules";

const USAGE: &str = "用法:
  meow-cfg render --config <我们自己的 config> --runtime <data/config.yaml> --data <数据目录>
  meow-cfg import --config <…> --runtime <…> --data <…> (--from <旧的 config.yaml> | --json)
  meow-cfg check [<我们自己的 config>]
  meow-cfg resolve [--timeout-ms N] <主机名>...

`import` 只取旧配置里的 proxies / proxy-groups / rules 三块，合进运行时那份（我们自己的
config 不动、订阅列表也不动）。`--json` 表示从 stdin 读宿主送来的 arguments（{\"yaml\": \"…\"}）。
`check` 只解析、只校验，不渲染也不落盘：宿主在替换活动配置之前用它（路径走 `SVCD_CONFIG`）。
`resolve` 打印主机名解析出来的 IPv4（每行一个），给本机 iptables 形态拼上游放行名单用；
没有 getent 的 BusyBox / Android 也靠它。`--timeout-ms` 默认 5000；超时退出码是 3。";

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let command = args.next();
    match command.as_deref() {
        Some("render") => match Options::parse(args) {
            Ok(options) => match render(&options) {
                Ok(true) => {
                    eprintln!(
                        "meow: 已从 {} 渲染 {}（订阅的 proxies / proxy-groups / rules 一起合进来）",
                        options.config.display(),
                        options.runtime.display()
                    );
                    ExitCode::SUCCESS
                }
                Ok(false) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("meow: {message}");
                    ExitCode::FAILURE
                }
            },
            Err(message) => usage_error(&message),
        },
        Some("import") => match Options::parse(args) {
            Ok(options) => match import(&options) {
                Ok(report) => {
                    println!("{report}");
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("meow: {message}");
                    ExitCode::FAILURE
                }
            },
            Err(message) => usage_error(&message),
        },
        // 给 shell 用的解析器：OpenWrt / BusyBox / Android 上没有 getent，
        // 靠系统 bin 解析会得到空名单，而空名单会让 iptables 把 meow 自己连上游代理的
        // 流量也抓回 tproxy（整机断网）。这里用和 meow 同一个系统解析器。
        Some("resolve") => resolve_command(args),
        Some("check") => check_command(args),
        _ => usage_error("缺子命令"),
    }
}

/// `resolve [--timeout-ms N] <主机名>...`：逐行打印 IPv4。
/// 退出码 0 = 全部解析出地址；1 = 有主机没解析出；3 = 有主机超时（shell 据此跳过该节点）。
fn resolve_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let mut timeout_ms: u64 = 5000;
    let mut hosts: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--timeout-ms" {
            match args.next().and_then(|value| value.parse::<u64>().ok()) {
                Some(ms) if ms > 0 => timeout_ms = ms,
                _ => return usage_error("--timeout-ms 后面要给正整数毫秒"),
            }
        } else {
            hosts.push(arg);
        }
    }
    if hosts.is_empty() {
        return usage_error("resolve 后面至少给一个主机名");
    }
    let timeout = Duration::from_millis(timeout_ms);
    let mut failed = false;
    let mut timed_out = false;
    for host in &hosts {
        match resolve_v4_timed(host, timeout, |name| resolve_v4(&name)) {
            Ok(ips) if !ips.is_empty() => {
                for ip in ips {
                    println!("{ip}");
                }
            }
            Ok(_) => {
                eprintln!("meow-cfg: 解析不出 IPv4 地址：{host}");
                failed = true;
            }
            Err(ResolveError::Timeout) => {
                eprintln!("meow-cfg: 解析超时（{timeout_ms}ms）：{host}");
                timed_out = true;
            }
            Err(ResolveError::Unresolved(error)) => {
                eprintln!("meow-cfg: 解析不出 IPv4 地址：{host}（{error}）");
                failed = true;
            }
        }
    }
    if timed_out {
        // 3 是给 shell 的：这个节点这次先跳过，别拿它当「域名不存在」。
        ExitCode::from(3)
    } else if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[derive(Debug)]
enum ResolveError {
    Unresolved(std::io::Error),
    Timeout,
}

/// `check [<path>]`：只解析、只校验，不渲染、不落盘、不碰数据目录。
///
/// 宿主在替换活动配置之前跑它（清单的 configCheck），候选文件路径走 `SVCD_CONFIG`。
/// 退出码非 0 = 这份配置不能让插件正常工作，stderr 那句话会进宿主的 409 响应。
fn check_command(mut args: impl Iterator<Item = String>) -> ExitCode {
    let path = args
        .next()
        .filter(|arg| !arg.starts_with('-'))
        .or_else(|| {
            env::var("SVCD_CONFIG")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| "config".to_string());
    match check(&path) {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("meow-cfg: {message}");
            ExitCode::FAILURE
        }
    }
}

/// 我们自己的 config 只在「插件自己读得懂」的范围内约定；这里校的是那些写错了不会报错、
/// 但会让某一形态静默失效的地方（schema 管不了的跨字段语义）。
fn check(path: &str) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("读不到 {path}: {error}"))?;
    if text.trim().is_empty() {
        return Err(format!("{path} 是空的：至少要有 mixed-port 这些顶层键"));
    }

    // 1. 受管键：这三个以前住在这里，现在由页面写进 state，meow.sh 渲染时会从运行时那份
    //    里摘掉。留在 config 里不会生效，只会让人以为改了有用。
    for key in ["proxy-mode", "lan-interface", "dns-port"] {
        if top_value(&text, key).is_some() {
            return Err(format!(
                "{path}：`{key}` 现在住在 <插件目录>/state 里（页面切换形态时写），\
                 写在 config 里不会生效——删掉这一行，用页面切"
            ));
        }
    }

    // 2. 端口和标记：这些值直接进 meow 的监听，写错了只能等启动失败才发现。
    for key in ["mixed-port", "port", "socks-port", "tproxy-port"] {
        if let Some(value) = top_value(&text, key) {
            check_port(key, &value)?;
        }
    }
    if let Some(value) = top_value(&text, "external-controller") {
        check_port("external-controller 的端口", port_of(&value))?;
    }
    if let Some(value) = top_value(&text, "routing-mark") {
        check_uint("routing-mark", &value, 1, 2_147_483_647)?;
    }

    // 3. DNS：router 形态的防火墙脚本按 dns.listen 的端口劫持 LAN 的 :53。开了 DNS 却没写
    //    listen，脚本就没端口可劫持，客户端解析直接超时。
    let mut dns = None;
    if let Some(block) = block_of(&text, "dns") {
        let enabled = nested_value(&block, "enable").as_deref() == Some("true");
        let listen = nested_value(&block, "listen");
        if enabled {
            let Some(listen) = listen else {
                return Err(format!(
                    "{path}：dns.enable 是 true，但 dns.listen 没写；\
                     网关形态要靠它决定劫持哪个端口，写 0.0.0.0:1053"
                ));
            };
            check_port("dns.listen 的端口", port_of(&listen))?;
            dns = Some(listen);
        } else if let Some(listen) = listen {
            dns = Some(listen);
        }
    }

    // 4. 规则集的 path：绝对路径会被 meow.sh 换成数据目录里的同名文件（它要保证规则集在
    //    data 里），写 /etc/rules.yaml 的人会得到一条静默不生效的规则。
    if let Some(block) = block_of(&text, "rule-providers") {
        for line in block.iter().skip(1) {
            let Some(rest) = line.trim_start().strip_prefix("path:") else {
                continue;
            };
            let value = strip_comment(rest)
                .trim()
                .trim_matches(|character| character == '\'' || character == '"');
            if value.starts_with('/') {
                return Err(format!(
                    "{path}：rule-providers 的 path 不能是绝对路径（'{value}'）；\
                     渲染时它会被换成数据目录里的同名文件，规则集就静默不见了——\
                     写成相对名字，或者 @DATA@/{}",
                    value.rsplit('/').next().unwrap_or("文件")
                ));
            }
        }
    }

    // 5. 入口：listeners 里每条的 port 也要在范围里（网关形态的透明代理入口就在这儿）。
    if let Some(block) = block_of(&text, "listeners") {
        for line in block.iter().skip(1) {
            let Some(rest) = line.trim_start().strip_prefix("port:") else {
                continue;
            };
            check_port("listeners 里的 port", strip_comment(rest).trim())?;
        }
    }

    let mixed = top_value(&text, "mixed-port").unwrap_or_else(|| "未设".to_string());
    let mut summary = format!("ok: mixed-port {mixed}");
    if let Some(listen) = dns {
        summary.push_str(&format!("，dns {listen}"));
    }
    if let Some(block) = block_of(&text, "listeners") {
        let count = block.iter().filter(|line| line.starts_with('-')).count();
        summary.push_str(&format!("，{count} 个入口"));
    }
    Ok(summary)
}

/// 顶格的 `<key>:` 的值；`null` / `~` / `{}` 当没写。
fn top_value(text: &str, key: &str) -> Option<String> {
    let block = block_of(text, key)?;
    let rest = header_rest(key, &block[0])?;
    let value = strip_comment(rest).trim().to_string();
    if value.is_empty() || is_unset(&value) {
        return None;
    }
    Some(value)
}

/// 块里缩进一层的 `<key>:` 的值（`dns:` 里的 `listen:`）。
fn nested_value(block: &[String], key: &str) -> Option<String> {
    for line in block.iter().skip(1) {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
        let value = strip_comment(rest).trim().to_string();
        if value.is_empty() || is_unset(&value) {
            return None;
        }
        return Some(value);
    }
    None
}

/// YAML 的注释必须前面有空白：值里的 `#`（密码、路径）不动。
fn strip_comment(rest: &str) -> &str {
    match rest.find(" #") {
        Some(at) => &rest[..at],
        None => rest,
    }
}

/// `<地址>:<端口>` 里的端口（值可能带引号：模板里 `external-controller: '0.0.0.0:9090'`）。
fn port_of(value: &str) -> &str {
    value
        .trim()
        .trim_matches(|character| character == '\'' || character == '"')
        .rsplit(':')
        .next()
        .unwrap_or_default()
}

fn check_port(name: &str, value: &str) -> Result<(), String> {
    check_uint(name, value, 1, 65535)
}

fn check_uint(name: &str, value: &str, min: u64, max: u64) -> Result<(), String> {
    let parsed: u64 = value
        .parse()
        .map_err(|_| format!("{name} 必须是数字（现在是 '{value}'）"))?;
    if parsed < min || parsed > max {
        return Err(format!("{name} 不在 {min}..{max}（现在是 {parsed}）"));
    }
    Ok(())
}

/// 带超时的解析。`getaddrinfo` 不能取消，就放到线程里跑；主线程等 `timeout` 就放弃。
/// 进程随后就退出，卡住的线程不会拖住调用方。
fn resolve_v4_timed<F>(
    host: &str,
    timeout: Duration,
    resolve: F,
) -> Result<Vec<Ipv4Addr>, ResolveError>
where
    F: FnOnce(String) -> std::io::Result<Vec<Ipv4Addr>> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();
    let host = host.to_string();
    std::thread::spawn(move || {
        let _ = sender.send(resolve(host));
    });
    match receiver.recv_timeout(timeout) {
        Ok(Ok(ips)) => Ok(ips),
        Ok(Err(error)) => Err(ResolveError::Unresolved(error)),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(ResolveError::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(ResolveError::Unresolved(
            std::io::Error::other("解析线程在返回前退出"),
        )),
    }
}

/// 域名 / IP 字面量 → IPv4 地址，去重保序。
/// 用 `ToSocketAddrs`（就是 meow 自己用的系统解析器），不依赖 getent / nslookup。
fn resolve_v4(host: &str) -> std::io::Result<Vec<Ipv4Addr>> {
    let mut out = Vec::new();
    for addr in (host, 0u16).to_socket_addrs()? {
        if let SocketAddr::V4(v4) = addr {
            if !out.contains(v4.ip()) {
                out.push(*v4.ip());
            }
        }
    }
    Ok(out)
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("meow-cfg: {message}\n{USAGE}");
    ExitCode::from(2)
}

struct Options {
    config: PathBuf,
    runtime: PathBuf,
    data: String,
    /// `import --from <文件>`：要导入的旧配置。
    from: Option<PathBuf>,
    /// `import --json`：stdin 是宿主送来的 arguments JSON（`{"yaml": "…"}`）。
    json: bool,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut config = None;
        let mut runtime = None;
        let mut data = None;
        let mut from = None;
        let mut json = false;
        let mut args = args.peekable();
        while let Some(flag) = args.next() {
            if flag == "--json" {
                json = true;
                continue;
            }
            let value = args
                .next()
                .ok_or_else(|| format!("{flag} 后面缺一个路径"))?;
            match flag.as_str() {
                "--config" => config = Some(PathBuf::from(value)),
                "--runtime" => runtime = Some(PathBuf::from(value)),
                "--data" => data = Some(value),
                "--from" => from = Some(PathBuf::from(value)),
                other => return Err(format!("不认识的参数 {other}")),
            }
        }
        Ok(Self {
            config: config.ok_or("缺少 --config")?,
            runtime: runtime.ok_or("缺少 --runtime")?,
            data: data.ok_or("缺少 --data")?,
            from,
            json,
        })
    }
}

/// 渲染并落盘。`Ok(true)` 表示文件真的变了。
fn render(options: &Options) -> Result<bool, String> {
    let config = fs::read_to_string(&options.config)
        .map_err(|error| format!("读不到 {}: {error}", options.config.display()))?;
    let rendered = substitute(&config, &options.data);
    let existing = fs::read_to_string(&options.runtime).ok();
    let mut output = match existing.as_deref() {
        Some(runtime) => merge(&rendered, runtime),
        None => rendered,
    };
    // 落盘的这份总是以换行收尾：合并那几步也是这么写出来的，两边一致才谈得上「没变就不写」。
    if !output.ends_with('\n') {
        output.push('\n');
    }
    if existing.as_deref() == Some(output.as_str()) {
        return Ok(false);
    }
    write_atomic(&options.runtime, &output)
        .map_err(|error| format!("写不到 {}: {error}", options.runtime.display()))?;
    Ok(true)
}

/// 导入一份旧的 config.yaml：只取 `proxies` / `proxy-groups` / `rules` 三块，合进运行时
/// 那份（`data/config.yaml`）。我们自己的 `config` 不动，订阅列表也保持原来那份——导入的
/// 是节点，不该顺手把订阅换掉。合并走的是同一条路（`merge`），所以 `pre-rules` 一样会并到
/// `rules` 头上。
fn import(options: &Options) -> Result<Report, String> {
    let raw = match &options.from {
        Some(path) => fs::read_to_string(path)
            .map_err(|error| format!("读不到 {}: {error}", path.display()))?,
        None => read_stdin()?,
    };
    let uploaded = if options.json {
        match json_string(&raw, "yaml") {
            Some(text) => text,
            // 大文件走宿主的上传：arguments 里给的是 {"$blob": id, "path": "…", "size": n}
            // （宿主会把内容落到盘上再把路径塞进来），这里直接读那个文件。
            None => {
                let path = json_string(&raw, "path")
                    .ok_or("没有收到 yaml 字段（配置内容），也没有可读的 path")?;
                fs::read_to_string(&path).map_err(|error| format!("读不到 {path}: {error}"))?
            }
        }
    } else {
        raw
    };

    let proxies = block_of(&uploaded, "proxies");
    let groups = block_of(&uploaded, "proxy-groups");
    let rules = block_of(&uploaded, "rules");
    if proxies.is_none() && groups.is_none() && rules.is_none() {
        return Err("上传的文件里没有 proxies / proxy-groups / rules，没什么可导入的".into());
    }
    let mut synthetic = String::new();
    for block in [&proxies, &groups, &rules].into_iter().flatten() {
        synthetic.push_str(&block.join("\n"));
        synthetic.push('\n');
    }
    // 订阅列表还是原来那份。
    let existing = fs::read_to_string(&options.runtime).ok();
    if let Some(block) = existing
        .as_deref()
        .and_then(|text| block_of(text, "subscriptions"))
    {
        synthetic.push_str(&block.join("\n"));
        synthetic.push('\n');
    }

    let config = fs::read_to_string(&options.config)
        .map_err(|error| format!("读不到 {}: {error}", options.config.display()))?;
    let mut output = merge(&substitute(&config, &options.data), &synthetic);
    if !output.ends_with('\n') {
        output.push('\n');
    }
    if existing.as_deref() != Some(output.as_str()) {
        write_atomic(&options.runtime, &output)
            .map_err(|error| format!("写不到 {}: {error}", options.runtime.display()))?;
    }
    Ok(Report {
        proxies: item_count(&proxies),
        groups: item_count(&groups),
        rules: item_count(&rules),
        subs: item_count(&block_of(&existing.unwrap_or_default(), "subscriptions")),
    })
}

/// 导入结果：能力钩子把这一行原样回给页面。
struct Report {
    proxies: usize,
    groups: usize,
    rules: usize,
    /// 运行时配置里还剩几个订阅。它们刷新时会把这次导入的节点整体换掉，页面要提醒一句。
    subs: usize,
}

impl std::fmt::Display for Report {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{{\"ok\":true,\"proxies\":{},\"groups\":{},\"rules\":{},\"subs\":{}}}",
            self.proxies, self.groups, self.rules, self.subs
        )
    }
}

/// 一个列表块里有几条（去掉 `xxx:` 头那一行）。只数顶格的 `- `：块里嵌套的列表
/// （`proxy-groups` 的 `proxies:` 那种）不是条目本身。
fn item_count(block: &Option<Vec<String>>) -> usize {
    block.as_ref().map_or(0, |block| {
        block
            .iter()
            .skip(1)
            .filter(|line| line.starts_with('-'))
            .count()
    })
}

fn read_stdin() -> Result<String, String> {
    use std::io::Read;
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|error| format!("读 stdin: {error}"))?;
    Ok(text)
}

/// 从宿主送来的 arguments JSON 里取一个字符串字段，顺带把 JSON 的转义还原（`\n`、`\"`、
/// `\\`、`\uXXXX`）。宿主送的帧很扁，只认第一个匹配——够用，也不引依赖。
fn json_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let after = &text[text.find(&needle)? + needle.len()..];
    let after = after.trim_start().strip_prefix(':')?.trim_start();
    let mut chars = after.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if escaped {
            escaped = false;
            match ch {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                other => out.push(other),
            }
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return Some(out),
            other => out.push(other),
        }
    }
    None
}

/// 占位符换成真路径。Windows 上数据目录里的 `\` 换成 `/`：这份是要塞进 YAML 的，
/// 正斜杠在 YAML 里更安全，meow 两种都认。
///
/// 整行注释（行首第一个非空白字符是 `#`）不动：模板的说明文字里就写着这两个占位符，
/// 换掉之后那段话就读不懂了。YAML 的值不可能以 `#` 起头，所以这个跳过是安全的。
fn substitute(config: &str, data: &str) -> String {
    let data = data.replace('\\', "/");
    let mut out = String::with_capacity(config.len());
    for line in config.lines() {
        if !out.is_empty() {
            out.push('\n');
        }
        if line.trim_start().starts_with('#') {
            out.push_str(line);
        } else {
            out.push_str(&line.replace("@DATA@", &data).replace("%DATA%", &data));
        }
    }
    if config.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 把我们自己的配置和订阅那几块合成运行时配置。
fn merge(rendered: &str, runtime: &str) -> String {
    // `pre-rules` 是我们自己的键：先取出来、从结果里摘掉（meow 不认识它），最后并到
    // `rules:` 的头上。
    let pre = block_of(rendered, PRE_RULES);
    let mut output = match &pre {
        Some(_) => strip_block(rendered, PRE_RULES),
        None => rendered.to_string(),
    };
    for key in MANAGED {
        if let Some(block) = block_of(runtime, key) {
            output = replace_block(&output, key, &block);
        }
    }
    match pre {
        Some(block) => prepend_rules(&output, &block),
        None => output,
    }
}

/// 删掉一个顶层键的整块（键行 + 它下面的内容）。跟 [`replace_block`] 用的是同一套「块」
/// 边界规则，所以列表项顶格写也认得。
fn strip_block(target: &str, key: &str) -> String {
    let lines: Vec<&str> = target.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut index = 0;
    while index < lines.len() {
        if header_rest(key, lines[index]).is_some() {
            index += 1;
            while index < lines.len() && !lines[index].is_empty() && is_body(lines[index]) {
                index += 1;
            }
            continue;
        }
        out.push(lines[index].to_string());
        index += 1;
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// 把 `pre-rules` 的条目并到 `rules:` 头上。已经在那儿的（上一次渲染写进去、meow 原样
/// 存下来的）就不再写第二遍——否则每次启动都会多几条。
fn prepend_rules(output: &str, pre: &[String]) -> String {
    let ours: Vec<String> = pre
        .iter()
        .skip(1)
        .map(|line| rule_item(line))
        .filter(|item| !item.is_empty())
        .collect();
    if ours.is_empty() {
        return output.to_string();
    }
    let existing: Vec<String> = block_of(output, "rules")
        .map(|block| block.iter().skip(1).map(|line| rule_item(line)).collect())
        .unwrap_or_default();
    if existing.starts_with(&ours) {
        // 上一次已经并过：原样保留，别叠第二遍。
        return output.to_string();
    }
    let mut merged = vec!["rules:".to_string()];
    merged.extend(ours);
    merged.extend(existing);
    replace_block(output, "rules", &merged)
}

/// 一条规则行 → `- 规则文本`（去掉原来的缩进和短横线），这样比 prefix 时不受缩进影响。
fn rule_item(line: &str) -> String {
    let text = line.trim();
    let text = text.strip_prefix('-').unwrap_or(text).trim();
    if text.is_empty() {
        String::new()
    } else {
        format!("- {text}")
    }
}

/// 顶格的 `<key>:` 那一行之后的部分；不是这个键就 `None`。
/// `proxies-xxx:` 之类的键不算：键名后面必须紧跟冒号。
fn header_rest<'a>(key: &str, line: &'a str) -> Option<&'a str> {
    line.strip_prefix(key)?.strip_prefix(':')
}

/// 块里的内容行：缩进的，或者顶格的列表项 `- name: …`。
fn is_body(line: &str) -> bool {
    matches!(line.chars().next(), Some(' ') | Some('\t') | Some('-'))
}

/// `null` / `~` / `{}`：meow 对「这个段没设过」的序列化，当它没写。
fn is_unset(rest: &str) -> bool {
    let value = rest.split('#').next().unwrap_or_default().trim();
    matches!(value, "null" | "~" | "{}")
}

/// 取一个顶层键的整块（键行 + 它下面的内容）。没有这个键、或者只有占位值时是 `None`。
fn block_of(text: &str, key: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|line| header_rest(key, line).is_some())?;
    if is_unset(header_rest(key, lines[start])?) {
        return None;
    }
    let mut end = start + 1;
    while end < lines.len() && !lines[end].is_empty() && is_body(lines[end]) {
        end += 1;
    }
    Some(
        lines[start..end]
            .iter()
            .map(|line| line.to_string())
            .collect(),
    )
}

/// 把 `block` 放到 `target` 里那个键的位置上（占着原来那一行，其它行一个不动）；
/// `target` 里没有这个键就补到末尾。原来那份块（包括重复出现的）整块丢掉。
fn replace_block(target: &str, key: &str, block: &[String]) -> String {
    let lines: Vec<&str> = target.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + block.len());
    let mut placed = false;
    let mut index = 0;
    while index < lines.len() {
        if header_rest(key, lines[index]).is_some() {
            if !placed {
                out.extend(block.iter().cloned());
                placed = true;
            }
            index += 1;
            while index < lines.len() && !lines[index].is_empty() && is_body(lines[index]) {
                index += 1;
            }
            continue;
        }
        out.push(lines[index].to_string());
        index += 1;
    }
    if !placed {
        if !out.last().is_none_or(String::is_empty) {
            out.push(String::new());
        }
        out.extend(block.iter().cloned());
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// 写进同目录的临时文件再 rename：meow 随时可能在读这份配置，不能让它读到半截。
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config.yaml");
    let scratch = path.with_file_name(format!("{name}.meow-cfg-{}.tmp", std::process::id()));
    fs::write(&scratch, text)?;
    match fs::rename(&scratch, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&scratch);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "\
mixed-port: 7890
geodata:
  mmdb-path: '@DATA@/Country.mmdb'
  geosite-path: '%DATA%/geosite.dat'
rule-providers:
  cn_domains:
    type: file
    path: '@DATA@/cn_domains.yaml'
";

    const RUNTIME: &str = "\
mixed-port: 7890
proxies:
- name: node-sub
  type: ss
  server: 1.2.3.4
proxy-groups:
- name: PROXY
  type: select
  proxies:
  - node-sub
rules:
- MATCH,PROXY
subscriptions:
- name: s1
  url: https://example.com/sub
";

    fn render_into(own: &str, runtime: &str, data: &str) -> String {
        merge(&substitute(own, data), runtime)
    }

    #[test]
    fn substitutes_both_placeholders() {
        let out = substitute("@DATA@/a %DATA%/b", "/plugin/data");
        assert_eq!(out, "/plugin/data/a /plugin/data/b");
    }

    #[test]
    fn keeps_the_placeholder_inside_whole_line_comments() {
        // 模板的说明文字里写着这两个占位符，换掉之后那段话就读不懂了。
        let config = "# @DATA@ / %DATA% 是占位符\nmmdb-path: '@DATA@/Country.mmdb'\n";
        let out = substitute(config, "/plugin/data");
        assert_eq!(
            out,
            "# @DATA@ / %DATA% 是占位符\nmmdb-path: '/plugin/data/Country.mmdb'\n"
        );
    }

    #[test]
    fn keeps_the_trailing_newline_as_it_was() {
        assert_eq!(substitute("a: 1", "/d"), "a: 1");
        assert_eq!(substitute("a: 1\n", "/d"), "a: 1\n");
    }

    #[test]
    fn windows_data_path_keeps_forward_slashes() {
        let out = substitute("@DATA@/a", "C:\\plugins\\meow\\data");
        assert_eq!(out, "C:/plugins/meow/data/a");
    }

    #[test]
    fn block_of_reads_a_top_level_list() {
        let block = block_of(RUNTIME, "proxies").expect("proxies");
        assert_eq!(block.len(), 4);
        assert_eq!(block[0], "proxies:");
        assert_eq!(block[3], "  server: 1.2.3.4");
    }

    #[test]
    fn block_of_stops_at_the_next_key() {
        let block = block_of(RUNTIME, "rules").expect("rules");
        assert_eq!(block, vec!["rules:", "- MATCH,PROXY"]);
    }

    #[test]
    fn block_of_keeps_an_empty_list() {
        // `[]` 是「确实没有」，要照搬；`null` / `~` / `{}` 是「没设过」，当没写。
        assert_eq!(
            block_of("rules: []\n", "rules").unwrap(),
            vec!["rules: []".to_string()]
        );
        assert_eq!(
            block_of("rules:\n", "rules").unwrap(),
            vec!["rules:".to_string()]
        );
        for placeholder in [
            "rules: null\n",
            "rules: ~\n",
            "rules: {}\n",
            "rules: null # x\n",
        ] {
            assert_eq!(block_of(placeholder, "rules"), None, "{placeholder}");
        }
    }

    fn top_level_count(text: &str, key: &str) -> usize {
        text.lines()
            .filter(|line| line.starts_with(&format!("{key}:")))
            .count()
    }

    #[test]
    fn merge_takes_the_subscription_blocks() {
        let out = render_into(OWN, RUNTIME, "/plugin/data");
        assert!(out.contains("- name: node-sub"), "{out}");
        assert!(out.contains("name: PROXY"), "{out}");
        assert!(out.contains("url: https://example.com/sub"), "{out}");
        assert!(out.contains("- MATCH,PROXY"));
        assert_eq!(top_level_count(&out, "proxies"), 1, "{out}");
        assert_eq!(top_level_count(&out, "rules"), 1, "{out}");
        assert_eq!(top_level_count(&out, "proxy-groups"), 1, "{out}");
        assert_eq!(top_level_count(&out, "subscriptions"), 1, "{out}");
    }

    #[test]
    fn merge_copies_the_subscription_blocks_verbatim() {
        // 订阅那几块是 meow 自己写出来的，原样搬；占位符只在我们自己的那份里渲染。
        let runtime = "rules:\n- RULE-SET,@DATA@/cn_domains.yaml,DIRECT\n";
        let out = render_into(OWN, runtime, "/plugin/data");
        assert!(
            out.contains("- RULE-SET,@DATA@/cn_domains.yaml,DIRECT"),
            "{out}"
        );
        assert!(out.contains("/plugin/data/Country.mmdb"), "{out}");
    }

    #[test]
    fn merge_replaces_our_own_block_in_place() {
        let own = "mixed-port: 7890\nproxies:\n- name: mine\nrules:\n- MATCH,DIRECT\n";
        let runtime = "proxies:\n- name: node-sub\nrules:\n- MATCH,PROXY\n";
        let out = render_into(own, runtime, "/plugin/data");
        assert_eq!(
            out,
            "mixed-port: 7890\nproxies:\n- name: node-sub\nrules:\n- MATCH,PROXY\n"
        );
    }

    #[test]
    fn merge_keeps_our_blocks_when_the_runtime_has_none() {
        let own = "proxies:\n- name: mine\nrules:\n- MATCH,DIRECT\n";
        let runtime = "proxies: null\nrules: []\n";
        let out = render_into(own, runtime, "/plugin/data");
        assert!(out.contains("- name: mine"), "{out}");
        // `[]` 是订阅真的没有规则了：跟着清空，不能拿 config 里的旧的顶回去。
        assert!(!out.contains("MATCH,DIRECT"), "{out}");
        assert!(out.contains("rules: []"), "{out}");
    }

    #[test]
    fn merge_does_not_resurrect_a_deleted_subscription() {
        let own = OWN.to_string() + "proxies:\n- name: stale-from-old-layout\n";
        let runtime = "proxies: []\nproxy-groups: []\nrules: []\nsubscriptions: []\n";
        let out = render_into(&own, runtime, "/plugin/data");
        assert!(!out.contains("stale-from-old-layout"), "{out}");
        assert!(out.contains("proxies: []"), "{out}");
    }

    #[test]
    fn merge_is_idempotent() {
        let once = render_into(OWN, RUNTIME, "/plugin/data");
        let twice = merge(&once, &once);
        assert_eq!(once, twice);
    }

    #[test]
    fn pre_rules_go_before_the_subscription_rules() {
        // 订阅生成的那几千条之前得有一条自己的：`SUB-RULE,cn-direct` 让 sub-rules 先命中。
        let own =
            format!("{OWN}pre-rules:\n- SUB-RULE,cn-direct\n- DOMAIN-SUFFIX,webx.xin,DIRECT\n");
        let out = render_into(&own, RUNTIME, "/plugin/data");
        let rules = block_of(&out, "rules").expect("rules");
        assert_eq!(rules[1], "- SUB-RULE,cn-direct", "{out}");
        assert_eq!(rules[2], "- DOMAIN-SUFFIX,webx.xin,DIRECT", "{out}");
        assert_eq!(rules[3], "- MATCH,PROXY", "{out}");
        assert!(
            !out.contains("pre-rules"),
            "meow 不认识这个键，不能留在结果里：\n{out}"
        );
    }

    #[test]
    fn pre_rules_are_not_added_twice() {
        let own = format!("{OWN}pre-rules:\n- SUB-RULE,cn-direct\n");
        let once = render_into(&own, RUNTIME, "/plugin/data");
        // meow 保存之后，运行时里第一行已经是我们的规则了——再渲染不能再叠一条。
        let twice = merge(&once, &once);
        assert_eq!(once, twice);
        assert_eq!(once.matches("SUB-RULE,cn-direct").count(), 1, "{once}");
    }

    #[test]
    fn pre_rules_alone_make_a_rules_block() {
        // 还没有订阅（运行时里没有 rules）：也得有 rules 段，否则这条规则无处可放。
        let own = format!("{OWN}pre-rules:\n- SUB-RULE,cn-direct\n");
        let out = render_into(&own, "proxies: []\n", "/plugin/data");
        assert_eq!(
            block_of(&out, "rules").unwrap(),
            vec!["rules:".to_string(), "- SUB-RULE,cn-direct".to_string()]
        );
    }

    #[test]
    fn no_pre_rules_means_no_rules_of_our_own() {
        let out = render_into(OWN, RUNTIME, "/plugin/data");
        let rules = block_of(&out, "rules").expect("rules");
        assert_eq!(
            rules,
            vec!["rules:".to_string(), "- MATCH,PROXY".to_string()]
        );
    }

    #[test]
    fn render_adds_a_trailing_newline_once() {
        // config 没有收尾换行时，第一遍补一个；第二遍就不该再动了。
        let dir = std::env::temp_dir().join(format!("meow-cfg-eol-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        let config = dir.join("config");
        let runtime = dir.join("data").join("config.yaml");
        fs::write(&config, "mixed-port: 7890\nrules:\n- MATCH,DIRECT").unwrap();
        let options = Options {
            config,
            runtime: runtime.clone(),
            data: dir.join("data").to_string_lossy().to_string(),
            from: None,
            json: false,
        };
        assert!(render(&options).unwrap());
        assert!(fs::read_to_string(&runtime).unwrap().ends_with('\n'));
        assert!(!render(&options).unwrap(), "第二遍不该再写");
        let _ = fs::remove_dir_all(&dir);
    }

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meow-cfg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        dir
    }

    #[test]
    fn import_takes_only_the_three_proxy_blocks() {
        let dir = tempdir("import");
        let config = dir.join("config");
        let runtime = dir.join("data").join("config.yaml");
        let own = format!("{OWN}pre-rules:\n- SUB-RULE,cn-direct\n");
        fs::write(&config, &own).unwrap();
        fs::write(
            &runtime,
            "subscriptions:\n- name: s1\n  url: https://example.com/sub\n",
        )
        .unwrap();
        let from = dir.join("old.yaml");
        fs::write(
            &from,
            "mixed-port: 1111\nsecret: old\nproxies:\n- name: old-node\n  type: ss\n\
             proxy-groups:\n- name: PROXY\n  type: select\nrules:\n- MATCH,PROXY\n",
        )
        .unwrap();
        let options = Options {
            config: config.clone(),
            runtime: runtime.clone(),
            data: dir.join("data").to_string_lossy().to_string(),
            from: Some(from),
            json: false,
        };

        let report = import(&options).unwrap();
        assert_eq!(
            report.to_string(),
            r#"{"ok":true,"proxies":1,"groups":1,"rules":1,"subs":1}"#
        );

        let out = fs::read_to_string(&runtime).unwrap();
        assert!(
            out.contains("- name: old-node"),
            "导入的节点没进来：\n{out}"
        );
        assert!(
            out.contains("url: https://example.com/sub"),
            "订阅列表该留着：\n{out}"
        );
        assert!(
            !out.contains("secret: old"),
            "旧配置里的其它键不该进来：\n{out}"
        );
        assert!(!out.contains("1111"), "旧配置里的端口不该进来：\n{out}");
        // pre-rules 照旧并到 rules 头上
        let rules = block_of(&out, "rules").unwrap();
        assert_eq!(rules[1], "- SUB-RULE,cn-direct", "{out}");
        assert_eq!(rules[2], "- MATCH,PROXY", "{out}");
        // 我们自己的 config 一个字不动
        assert_eq!(fs::read_to_string(&config).unwrap(), own);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_reads_the_blob_path_the_host_hands_over() {
        // 大文件走宿主的上传：arguments 里是 {"yaml": {"$blob": id, "path": "…"}}，
        // 内容要按路径读，而不是当成字符串。
        let dir = tempdir("import-blob");
        let config = dir.join("config");
        let runtime = dir.join("data").join("config.yaml");
        fs::write(&config, OWN).unwrap();
        fs::write(&runtime, "mixed-port: 7890\n").unwrap();
        let blob = dir.join("upload.yaml");
        fs::write(&blob, "proxies:\n- name: blob-node\n  type: direct\n").unwrap();
        let frame = dir.join("frame.json");
        fs::write(
            &frame,
            format!(
                "{{\"yaml\":{{\"$blob\":\"sha256:abc\",\"path\":{:?},\"size\":1}}}}",
                blob.to_string_lossy()
            ),
        )
        .unwrap();
        let options = Options {
            config,
            runtime: runtime.clone(),
            data: dir.join("data").to_string_lossy().to_string(),
            from: Some(frame),
            json: true,
        };
        let report = import(&options).unwrap();
        assert_eq!(report.proxies, 1, "{}", report);
        let out = fs::read_to_string(&runtime).unwrap();
        assert!(out.contains("- name: blob-node"), "{out}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_needs_at_least_one_block() {
        let dir = tempdir("import-empty");
        let config = dir.join("config");
        let runtime = dir.join("data").join("config.yaml");
        fs::write(&config, OWN).unwrap();
        let from = dir.join("old.yaml");
        fs::write(&from, "mixed-port: 7890\nsecret: x\n").unwrap();
        let options = Options {
            config,
            runtime: runtime.clone(),
            data: dir.join("data").to_string_lossy().to_string(),
            from: Some(from),
            json: false,
        };
        assert!(import(&options).is_err());
        assert!(!runtime.exists(), "失败时不该落盘");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_string_decodes_the_host_frame() {
        // 宿主送的 arguments 是 JSON：换行、引号、反斜杠都是转义过的。
        let frame = r#"{"yaml":"a: 1\nb: \"x\"\nc: \\\u4e2d"}"#;
        assert_eq!(
            json_string(frame, "yaml").unwrap(),
            "a: 1\nb: \"x\"\nc: \\中"
        );
    }

    #[test]
    fn resolve_v4_reads_literals_and_drops_v6() {
        // IP 字面量不查 DNS，直接命中。
        assert_eq!(
            resolve_v4("203.0.113.7").unwrap(),
            vec![Ipv4Addr::new(203, 0, 113, 7)]
        );
        // IPv6 字面量不是 v4 iptables 规则的目标：返回空，让调用方按「没解析出 v4」处理。
        assert!(resolve_v4("::1").unwrap().is_empty());
    }

    #[test]
    fn resolve_v4_timed_gives_up_instead_of_hanging() {
        // 解析器卡住时主线程必须按超时返回，不能跟着一起卡——没有 timeout applet
        // 的机器（OpenWrt / BusyBox）就靠这条守住 started 的预算。
        let started = std::time::Instant::now();
        let outcome = resolve_v4_timed("slow.invalid", Duration::from_millis(20), |_| {
            std::thread::sleep(Duration::from_millis(300));
            Ok(Vec::new())
        });
        assert!(matches!(outcome, Err(ResolveError::Timeout)));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn resolve_v4_timed_returns_addresses() {
        let outcome = resolve_v4_timed("any", Duration::from_secs(1), |_| {
            Ok(vec![Ipv4Addr::LOCALHOST])
        })
        .unwrap();
        assert_eq!(outcome, vec![Ipv4Addr::LOCALHOST]);
    }

    #[test]
    fn render_writes_only_the_runtime_file() {
        let dir = std::env::temp_dir().join(format!("meow-cfg-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        let config = dir.join("config");
        let runtime = dir.join("data").join("config.yaml");
        fs::write(&config, OWN).unwrap();
        fs::write(&runtime, RUNTIME).unwrap();

        let options = Options {
            config: config.clone(),
            runtime: runtime.clone(),
            data: dir.join("data").to_string_lossy().to_string(),
            from: None,
            json: false,
        };
        assert!(render(&options).unwrap());
        let own = fs::read_to_string(&config).unwrap();
        assert_eq!(own, OWN, "我们自己的 config 一个字都不该动");
        let out = fs::read_to_string(&runtime).unwrap();
        assert!(out.contains("- name: node-sub"));
        assert!(!out.contains("@DATA@"));

        // 第二次：内容一样，不该再写。
        assert!(!render(&options).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 写一份临时文件，返回路径；调用方负责删目录。
    fn config_file(dir: &std::path::Path, text: &str) -> String {
        let path = dir.join("config");
        fs::write(&path, text).unwrap();
        path.to_string_lossy().to_string()
    }

    #[test]
    fn the_packaged_config_passes_the_check() {
        // 包里那份（payload/config.yaml）就是用户拿到的起点，它得能过自己的 check。
        let dir = std::env::temp_dir().join(format!("meow-check-template-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let packaged = include_str!("../../package/payload/config.yaml");
        let path = config_file(&dir, packaged);
        let summary = check(&path).expect("packaged config is valid");
        assert!(summary.contains("mixed-port 7890"), "{summary}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn managed_keys_are_rejected_with_where_they_live_now() {
        // 这三个键 1.x 时住在这里，现在由页面写进 state；留在这儿不会生效。
        let dir = std::env::temp_dir().join(format!("meow-check-managed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = config_file(&dir, "mixed-port: 7890\nproxy-mode: pc\n");
        let error = check(&path).expect_err("managed key rejected");
        assert!(error.contains("state"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ports_must_be_in_range() {
        let dir = std::env::temp_dir().join(format!("meow-check-port-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let path = config_file(&dir, "mixed-port: 70000\n");
        let error = check(&path).expect_err("port out of range");
        assert!(error.contains("不在 1..65535"), "{error}");

        // 带引号的 external-controller 是模板里的写法，不该被当成非法端口。
        let path = config_file(
            &dir,
            "mixed-port: 7890\nexternal-controller: '0.0.0.0:9090'\n",
        );
        check(&path).expect("quoted controller is fine");

        let path = config_file(
            &dir,
            "mixed-port: 7890\nexternal-controller: '0.0.0.0:99999'\n",
        );
        let error = check(&path).expect_err("controller port out of range");
        assert!(error.contains("external-controller"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dns_style_needs_a_listen_port_but_the_template_has_one() {
        let dir = std::env::temp_dir().join(format!("meow-check-dns-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let path = config_file(
            &dir,
            "mixed-port: 7890\ndns:\n  enable: true\n  listen: null\n",
        );
        let error = check(&path).expect_err("dns without listen");
        assert!(error.contains("dns.listen"), "{error}");

        // 关掉 DNS 就不需要 listen。
        let path = config_file(&dir, "mixed-port: 7890\ndns:\n  enable: false\n");
        check(&path).expect("dns off needs no listen");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_absolute_rule_provider_path_is_rejected() {
        // meow.sh 渲染时会把绝对路径换成数据目录里的同名文件，规则集会静默消失。
        let dir = std::env::temp_dir().join(format!("meow-check-path-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = config_file(
            &dir,
            "mixed-port: 7890\nrule-providers:\n  cn:\n    type: file\n    path: /etc/cn.yaml\n",
        );
        let error = check(&path).expect_err("absolute path rejected");
        assert!(error.contains("不能是绝对路径"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }
}
