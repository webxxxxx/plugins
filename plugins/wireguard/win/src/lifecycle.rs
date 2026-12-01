//! 生命周期子命令：prepare / stop / status。
//!
//! 宿主对 `exec` 插件的规定：`lifecycle.start` 在每次 spawn `run` 之前跑一次、
//! 必须退出、不建适配器；`lifecycle.stop` 在进程被强杀之后跑，只做收尾。所以
//! prepare 只生成密钥、迁移旧 peer、落盘默认设置；stop 只撤自己加的规则和
//! pidfile，绝不按 pid 发信号（强杀留下的 pid 可能已经被系统复用给别的进程）。

use serde_json::json;

use crate::keys;
use crate::paths::Paths;
use crate::peers;
use crate::settings;
use crate::tunnel;
use crate::uapi;

pub fn prepare(paths: &Paths) -> Result<(), String> {
    paths.ensure_data_dir()?;
    // load 顺带完成 1.0 的 config 迁移和首次运行落盘。
    let settings = settings::load(paths)?;
    keys::ensure_server_keys(paths)?;
    peers::migrate_legacy(paths, &settings)?;
    crate::log(&format!(
        "准备完成：网段 {}，服务端地址 {}，端口 {}",
        settings.net, settings.addr, settings.port
    ));
    // 桌面 Windows 不存在 shell 版「等 LAN 口拿到 IPv4」的场景；默认路由口的
    // 解析放在 up 里做（它只影响转发，解析不出来就跳过）。
    Ok(())
}

pub fn stop(paths: &Paths) -> Result<(), String> {
    tunnel::firewall_remove();
    // 宿主在 Windows 上是直接强杀，父进程没了不代表 gotatun 也走了：它还占着
    // wintun 适配器。这里按 pidfile + 映像名再收一次（shell 版的 stop_gotatun
    // 同一个道理），然后删文件。pidfile 被复用的情况由 process_running 挡住。
    tunnel::stop_gotatun(paths);
    let _ = std::fs::remove_file(paths.gotatun_pid());
    let _ = std::fs::remove_file(paths.guardian_pid());
    let _ = std::fs::remove_file(paths.guardian_beat());
    crate::log("已停止");
    Ok(())
}

/// `svc status` 的 probe 读这一行 JSON，形状照抄 wireguard.sh 的 do_status。
pub fn status(paths: &Paths) -> Result<(), String> {
    let settings = settings::load(paths)?;
    let value = if tunnel::gotatun_alive(paths) {
        json!({
            "running": true,
            "interface": uapi::INTERFACE,
            "impl": tunnel::implementation(paths),
            "listen_port": settings.port,
            "peers": tunnel::active_peers().unwrap_or(0),
            "lan": settings.lan_if,
        })
    } else {
        json!({
            "running": false,
            "interface": uapi::INTERFACE,
            "impl": tunnel::implementation(paths),
            "reason": "no interface",
        })
    };
    println!("{value}");
    Ok(())
}
