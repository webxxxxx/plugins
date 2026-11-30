//! wireguard 插件的 Windows 入口。
//!
//! 一个二进制三种身份，靠子命令区分（清单里 exec 指 `run`，lifecycle 指
//! `prepare` / `stop` / `status`，五个能力都挂 `hook <能力>`）：
//!
//! ```text
//! wireguard.exe prepare        生成密钥、迁移旧 peer、落盘默认设置；必须退出，不建适配器
//! wireguard.exe run            前台看守（先起隧道，再循环）；由宿主监督、被宿主终止
//! wireguard.exe stop           进程被宿主收掉之后收尾
//! wireguard.exe status         一行 JSON，给 svc status 的 probe
//! wireguard.exe hook <能力>    state / save_settings / add_peer / remove_peer / peer_config
//! ```
//!
//! 网络层全部是 Windows 独有的（netsh、WinTun、命名管道、tasklist），没有可移植
//! 的第二实现；非 Windows 目标直接报一句清楚的错，而不是编出一个不能用的二进制。

#[cfg(not(windows))]
compile_error!(
    "wireguard-win 只能在 x86_64-pc-windows-msvc 目标上构建：\
     网络层用的是 netsh / WinTun / 命名管道，没有别的平台实现。"
);

#[cfg(windows)]
mod guardian;
#[cfg(windows)]
mod hooks;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod lifecycle;
#[cfg(windows)]
mod paths;
#[cfg(windows)]
mod peers;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod tunnel;
#[cfg(windows)]
mod uapi;
#[cfg(windows)]
mod wintun;

/// 日志一律走 stderr：stdout 在钩子里是结果、在 run 里是宿主的协议通道，
/// 都不能被日志污染。格式和 shell 版的 log() 一致，便于对照两边日志。
#[cfg(windows)]
pub(crate) fn log(message: &str) {
    eprintln!("wireguard: {message}");
}

/// peer 的 created 字段：Unix 秒。系统时钟回拨时给 0，和 shell 的 `date || echo 0` 同义。
#[cfg(windows)]
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(windows)]
fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let command = match arguments.next() {
        Some(command) => command.to_string_lossy().into_owned(),
        None => usage(),
    };
    let rest: Vec<String> = arguments
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();

    let paths = match paths::Paths::discover() {
        Ok(paths) => paths,
        Err(e) => {
            // 钩子的错误文本必须走 stdout，宿主才会把它显示到页面上。
            if command == "hook" {
                println!("{e}");
            }
            eprintln!("wireguard: {e}");
            std::process::exit(1);
        }
    };

    let outcome = match command.as_str() {
        "prepare" => lifecycle::prepare(&paths),
        "run" => guardian::run(&paths),
        "stop" => lifecycle::stop(&paths),
        "status" => lifecycle::status(&paths),
        "hook" => hook(&paths, rest.first().map(String::as_str).unwrap_or("")),
        other => {
            eprintln!("wireguard: 未知子命令：{other}");
            usage();
        }
    };

    if let Err(e) = outcome {
        eprintln!("wireguard: {e}");
        std::process::exit(1);
    }
}

/// 钩子的结果写 stdout；失败时错误文本也写 stdout 并退出 1（stderr 那一份由
/// main 统一补），宿主会把它作为 isError 的文本交给页面。
#[cfg(windows)]
fn hook(paths: &paths::Paths, name: &str) -> Result<(), String> {
    match hooks::call(paths, name) {
        Ok(text) => {
            println!("{text}");
            Ok(())
        }
        Err(e) => {
            println!("{e}");
            Err(e)
        }
    }
}

#[cfg(windows)]
fn usage() -> ! {
    eprintln!("usage: wireguard prepare|run|stop|status|hook <capability>");
    std::process::exit(2);
}
