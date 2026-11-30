//! Windows 上的隧道：gotatun 进程 + WinTun 适配器 + netsh / 防火墙。
//!
//! 只有用户态后端。Windows 没有 wireguard.ko，`WG_IMPL=kernel` 在这里没有意义，
//! 启动时回落成 userspace 并在日志里说一句（页面上的设置表单也不暴露这一项）。
//!
//! 分工和 shell 版一致：`up` 把隧道拉起来（这里就是 `ensure_up`），看守循环
//! 负责它死了重建；本模块不决定「什么时候重建」，只提供「怎么建 / 怎么拆」。

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::keys;
use crate::paths::Paths;
use crate::settings::Settings;
use crate::uapi;
use crate::wintun;

/// CREATE_NO_WINDOW。插件由宿主在后台起，任何子进程都不许弹控制台窗口 ——
/// 一弹窗，用户的桌面就会被一个黑框打断。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 防火墙规则名。stop 时按这个名字删，所以必须是固定的。
const FIREWALL_RULE: &str = "svcd-wireguard";

const PIPE_WAIT: Duration = Duration::from_secs(15);
const PIPE_POLL: Duration = Duration::from_millis(250);

fn quiet_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn run(program: &str, args: &[&str]) -> Result<Output, String> {
    quiet_command(program)
        .args(args)
        .output()
        .map_err(|e| format!("执行 {program} 失败：{e}"))
}

fn netsh(args: &[&str]) -> Result<Output, String> {
    run("netsh", args)
}

/// netsh/tasklist 的输出在中文系统上是 GBK，按 UTF-8 有损转换会把说明文字变成
/// 替换符，但命令名和数字仍是 ASCII，够拼日志用了。
fn output_text(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let text = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    text.trim().replace('\n', " ")
}

/// 读 pidfile。宿主强杀留下的 pidfile 里那个 pid 可能已经复用，所以任何
/// 「按 pid 干活」的地方都还要核对进程名。
pub fn read_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// pid 对应的进程是否还是指定的那个程序。`tasklist /FI "PID eq N"` 没命中时只
/// 打印一行说明、不报错，所以必须核对映像名，不能只看命令成功与否。
pub fn process_running(pid: u32, image: &str) -> bool {
    let filter = format!("PID eq {pid}");
    let Ok(output) = run("tasklist", &["/NH", "/FI", filter.as_str(), "/FO", "CSV"]) else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    text.contains(&format!("\"{}\"", image.to_ascii_lowercase()))
}

pub fn gotatun_alive(paths: &Paths) -> bool {
    match read_pid(&paths.gotatun_pid()) {
        Some(pid) => process_running(pid, "gotatun.exe"),
        None => false,
    }
}

/// state/status 里报的后端名。Windows 只有一种：包里带 gotatun.exe 就是
/// userspace，否则什么也起不来。
pub fn implementation(paths: &Paths) -> &'static str {
    if paths.gotatun_exe().is_file() {
        "userspace"
    } else {
        "none"
    }
}

/// 起 gotatun：`gotatun.exe wg0 --wintun <data\wintun.dll> --log <data\gotatun.log>`。
/// 进程必须活到宿主停服，所以这里只 spawn、不 wait。
fn start_gotatun(paths: &Paths) -> Result<u32, String> {
    let exe = paths.gotatun_exe();
    if !exe.is_file() {
        return Err(format!(
            "包里没有 {}：Windows 只能用 gotatun 用户态后端",
            exe.display()
        ));
    }
    let dll = wintun::ensure_files(paths)?;
    paths.ensure_data_dir()?;
    let log = paths.gotatun_log();
    // 上一次的日志对这次排障没有价值；gotatun 自己用 File::create，本来也会截断，
    // 这里先删是为了让「<--log 文件没建出来」和「建出来但是空的」可区分。
    let _ = fs::remove_file(&log);
    let err_log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.gotatun_err_log())
        .map_err(|e| format!("打不开 {}：{e}", paths.gotatun_err_log().display()))?;

    // stdout 是宿主的协议通道（这里已经是后台看守进程，仍然不能写），stderr 单独
    // 落到 err.log：--log 是 gotatun 自己打开的文件，进程在打开它之前就失败时
    // （比如 wintun.dll 加载不了），错误只有 stderr 上这一份。
    let mut command = quiet_command(&exe);
    command
        .arg(uapi::INTERFACE)
        .arg("--wintun")
        .arg(&dll)
        .arg("--log")
        .arg(&log)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err_log));
    let child = command
        .spawn()
        .map_err(|e| format!("起不了 gotatun（{}）：{e}", exe.display()))?;
    let pid = child.id();
    // 丢掉 Child 不会杀进程，只是不再有 wait 句柄；gotatun 的存活靠 pidfile +
    // tasklist 判断。
    drop(child);
    if let Err(e) = fs::write(paths.gotatun_pid(), format!("{pid}\n")) {
        let pid_text = pid.to_string();
        let _ = run("taskkill", &["/PID", pid_text.as_str(), "/T", "/F"]);
        return Err(format!("写不了 {}：{e}", paths.gotatun_pid().display()));
    }
    crate::log(&format!(
        "已启动 gotatun（pid {pid}，日志 {}）",
        log.display()
    ));
    Ok(pid)
}

/// 收掉 gotatun。只在确认 pid 还是 gotatun.exe 时才动手（pid 可能已被复用）。
pub fn stop_gotatun(paths: &Paths) {
    if let Some(pid) = read_pid(&paths.gotatun_pid()) {
        if process_running(pid, "gotatun.exe") {
            let pid_text = pid.to_string();
            // /T 连带 wintun 适配器的会话，/F 不给对话框留机会（这是无窗口进程）。
            let _ = run("taskkill", &["/PID", pid_text.as_str(), "/T", "/F"]);
        }
    }
    let _ = fs::remove_file(paths.gotatun_pid());
}

/// 等 gotatun 把 UAPI 管道建出来。每 250ms 试连一次，最长 15 秒。
fn wait_pipe(paths: &Paths, timeout: Duration) -> Result<(), String> {
    let pipe = uapi::pipe_path(uapi::INTERFACE);
    let started = Instant::now();
    // 进程刚 spawn 时 tasklist 可能还看不到它，连续几次都看不到才断定它已经退出。
    let mut misses = 0;
    while started.elapsed() < timeout {
        if uapi::probe(&pipe) {
            return Ok(());
        }
        if gotatun_alive(paths) {
            misses = 0;
        } else {
            misses += 1;
            if misses >= 3 {
                return Err(start_failure(paths));
            }
        }
        sleep(PIPE_POLL);
    }
    Err(format!(
        "gotatun 没在 {} 秒内建好 UAPI 管道（{}）；看 {}。\
         命名管道的 ACL 只给 Administrators，插件不是管理员时也会连不上",
        timeout.as_secs(),
        pipe,
        paths.gotatun_log().display()
    ))
}

/// gotatun 已经退出：把 stderr 的最后几行带进错误里，别让用户只看到一句「管道没
/// 起来」。wintun 建适配器要管理员权限，普通用户起 svcd 时必失败（0x5 拒绝访问），
/// 这是 Windows 上最常见的一种，单独给出修法。
fn start_failure(paths: &Paths) -> String {
    let err_log = paths.gotatun_err_log();
    let text = std::fs::read_to_string(&err_log).unwrap_or_default();
    let tail: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .rev()
        .take(4)
        .collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    let mut message = format!(
        "gotatun 启动失败（{}）：{}",
        err_log.display(),
        if tail.is_empty() {
            "没有留下错误输出".to_string()
        } else {
            tail.join(" / ")
        }
    );
    let denied = text.contains("WintunCreateAdapter")
        || text.contains("拒绝访问")
        || text.contains("Access is denied")
        || text.contains("0x00000005");
    if denied {
        message.push_str(
            "；wintun 建适配器要管理员权限：把 svcd 装成 Windows 服务\
             （svcd install-service --target scm），或以管理员身份运行 svcd",
        );
    }
    message
}

/// 把服务端私钥、端口和 peers.tsv 里的全部 peer 推给 gotatun。`replace_peers`
/// 让它成为幂等的重放（看守每 30 秒会重放一次，防适配器被系统重置后丢配置）。
pub fn apply_config(paths: &Paths, settings: &Settings) -> Result<(), String> {
    let private = keys::read_key_file(&paths.server_key())?
        .ok_or_else(|| "服务端私钥还没生成（先跑 prepare）".to_string())?;
    let peers = crate::peers::read(&paths.peers())?;
    let mut entries = Vec::new();
    for peer in peers {
        if peer.addr.is_empty() || peer.public_key.is_empty() {
            continue;
        }
        match keys::decode(&peer.public_key) {
            Ok(public) => entries.push((peer.addr, keys::to_hex(&public))),
            Err(e) => crate::log(&format!(
                "跳过 peer {}：公钥不是合法的 base64（{e}）",
                peer.name
            )),
        }
    }
    let request = uapi::build_set_request(&keys::to_hex(&private), settings.port, true, &entries);
    uapi::send(&uapi::pipe_path(uapi::INTERFACE), &request).map(|_| ())
}

/// 单个 peer 的即时应用（add_peer 用）。管道不在时报错，由调用方决定是否当警告。
pub fn apply_peer(public_key: &str, addr: &str) -> Result<(), String> {
    let public = keys::decode(public_key)?;
    let request = uapi::build_add_peer_request(&keys::to_hex(&public), addr);
    uapi::send(&uapi::pipe_path(uapi::INTERFACE), &request).map(|_| ())
}

/// 从 UAPI 删一个 peer。管道不在时报错，由调用方决定是否当警告。
pub fn remove_peer(public_key: &str) -> Result<(), String> {
    let public = keys::decode(public_key)?;
    let request = uapi::build_remove_peer_request(&keys::to_hex(&public));
    uapi::send(&uapi::pipe_path(uapi::INTERFACE), &request).map(|_| ())
}

/// 当前 UAPI 里登记的对端个数（state.status 的 active_peers）。
pub fn active_peers() -> Result<usize, String> {
    let lines = uapi::send(&uapi::pipe_path(uapi::INTERFACE), uapi::GET_REQUEST)?;
    Ok(uapi::count_peers(&lines))
}

fn adapter_has_address(interface: &str, address: &str) -> bool {
    let name = format!("name={interface}");
    match netsh(&["interface", "ipv4", "show", "addresses", name.as_str()]) {
        Ok(output) => String::from_utf8_lossy(&output.stdout).contains(address),
        Err(_) => false,
    }
}

/// 给 wg0 设静态地址。目前只支持 /24，掩码固定 255.255.255.0（check_settings
/// 也只放 /24 进来）；地址已经在就跳过，重放时不反复 set。
pub fn set_adapter_address(interface: &str, address: &str) -> Result<(), String> {
    if adapter_has_address(interface, address) {
        return Ok(());
    }
    let name = format!("name={interface}");
    let output = netsh(&[
        "interface",
        "ipv4",
        "set",
        "address",
        name.as_str(),
        "static",
        address,
        "255.255.255.0",
    ])?;
    if !output.status.success() {
        return Err(format!(
            "设不了 {interface} 的地址 {address}：{}",
            output_text(&output)
        ));
    }
    Ok(())
}

/// 放行 UDP 入站。规则先删再加：改端口后重建时，旧规则还指着旧端口。
/// 失败只记日志 —— shell 版对 iptables 失败也是这个态度，规则可能被别的策略
/// 接管了；隧道本身不依赖这一条。
pub fn firewall_allow(port: u16) {
    let name = format!("name={FIREWALL_RULE}");
    // 规则不存在时 netsh 返回非零，这是正常路径。
    let _ = netsh(&["advfirewall", "firewall", "delete", "rule", name.as_str()]);
    let local_port = format!("localport={port}");
    match netsh(&[
        "advfirewall",
        "firewall",
        "add",
        "rule",
        name.as_str(),
        "dir=in",
        "action=allow",
        "protocol=UDP",
        local_port.as_str(),
    ]) {
        Ok(output) if output.status.success() => {}
        Ok(output) => crate::log(&format!(
            "加防火墙规则 {FIREWALL_RULE} 失败：{}",
            output_text(&output)
        )),
        Err(e) => crate::log(&format!("加防火墙规则 {FIREWALL_RULE} 失败：{e}")),
    }
}

/// stop 时撤掉放行规则；不按 pid 发信号（那是宿主的活，pid 也可能已复用）。
pub fn firewall_remove() {
    let name = format!("name={FIREWALL_RULE}");
    let _ = netsh(&["advfirewall", "firewall", "delete", "rule", name.as_str()]);
}

fn default_route_interface() -> Option<String> {
    // 读默认路由那张网卡。netsh/route 的输出随系统语言变，PowerShell 的
    // InterfaceAlias 是稳定字段；没有 PowerShell 就跳过转发。
    let output = run(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-NetRoute -DestinationPrefix '0.0.0.0/0' | Sort-Object RouteMetric | Select-Object -First 1).InterfaceAlias",
        ],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn lan_interface(settings: &Settings) -> Option<String> {
    match settings.lan_if.as_str() {
        "" | "auto" => default_route_interface(),
        name => Some(name.to_string()),
    }
}

/// 打开 LAN 口的 IPv4 转发。失败只记日志：转发不通影响的是「对端能不能到 LAN」，
/// 不是隧道本身。
fn enable_forwarding(settings: &Settings) {
    let Some(interface) = lan_interface(settings) else {
        crate::log("解析不出默认路由的接口名，跳过转发设置");
        return;
    };
    let by_name = format!("name={interface}");
    let by_interface = format!("interface={interface}");
    // netsh 这个子命令的参数名是 interface=，而设置页/契约里写作 name=。两种写法
    // 都试一次，谁先成功算谁。
    for argument in [&by_name, &by_interface] {
        if let Ok(output) = netsh(&[
            "interface",
            "ipv4",
            "set",
            "interface",
            argument.as_str(),
            "forwarding=enabled",
        ]) {
            if output.status.success() {
                return;
            }
        }
    }
    crate::log(&format!(
        "打开 {interface} 的转发失败（多半不是管理员），对端访问 LAN 会不通"
    ));
}

/// 起隧道：gotatun → 等管道 → 推配置 → 设地址 → 放行防火墙 → 开转发。
/// 任何一步失败都把刚起的 gotatun 收掉，不在半截状态上留一个进程。
pub fn ensure_up(paths: &Paths, settings: &Settings) -> Result<(), String> {
    if settings.wg_impl == "kernel" {
        crate::log("Windows 只有 gotatun 用户态后端：WG_IMPL=kernel 按 userspace 处理");
    }
    if !gotatun_alive(paths) {
        start_gotatun(paths)?;
    }
    let result = (|| -> Result<(), String> {
        wait_pipe(paths, PIPE_WAIT)?;
        apply_config(paths, settings)?;
        set_adapter_address(uapi::INTERFACE, &settings.addr)?;
        firewall_allow(settings.port);
        enable_forwarding(settings);
        Ok(())
    })();
    if let Err(error) = &result {
        crate::log(&format!("隧道启动失败，收掉 gotatun：{error}"));
        stop_gotatun(paths);
    }
    result
}
