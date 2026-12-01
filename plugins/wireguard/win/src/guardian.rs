//! 看守进程（清单里 `exec` 指向的就是 `wireguard.exe run`）。
//!
//! 它有两个职责，和 shell 版的 wireguardd.sh 一样：
//!   1. 启动时把隧道拉起来（先隧道，再看守：反过来的话看守会和 up 抢同一个管道）；
//!   2. 在前台盯着：gotatun 死了就重建，每 30 秒重放一次 peer 配置。
//!
//! 宿主的终止方式是强杀（Windows 上没有 SIGTERM），所以这里不装退出处理；
//! 收尾的事（撤防火墙规则、清 pidfile）归 `stop`。

use std::fs;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::paths::Paths;
use crate::settings;
use crate::tunnel;

const TICK: Duration = Duration::from_secs(5);
const REPLAY_EVERY: Duration = Duration::from_secs(30);
/// 重建失败后多等一会儿，别每 5 秒刷一次日志、也别人为地把 gotatun 反复点着。
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(20);

pub fn run(paths: &Paths) -> Result<(), String> {
    paths.ensure_data_dir()?;
    let guardian_pid = paths.guardian_pid();
    write_pid(&guardian_pid)?;
    let beat = paths.guardian_beat();
    touch_beat(&beat);
    let settings = settings::load(paths)?;

    let mut last_replay = Instant::now();
    let mut retry_at: Option<Instant> = None;
    match tunnel::ensure_up(paths, &settings) {
        Ok(()) => crate::log("隧道已启动"),
        // 起来失败也继续看守：页面还能读状态，宿主重启一次就能再试一遍。
        // 隔一会儿再试，别在启动瞬间连打两次。
        Err(e) => {
            crate::log(&format!("隧道启动失败，看守会重试：{e}"));
            retry_at = Some(Instant::now() + RETRY_AFTER_FAILURE);
        }
    }
    loop {
        // save_settings 在钩子里跑，钩子拆隧道时顺手删了 pidfile（stop 的收尾规矩）；
        // 这里补回来，否则 status.guardian 会一直报 false。存在就不写，省一次写盘。
        if !guardian_pid.exists() {
            let _ = write_pid(&guardian_pid);
        }
        // 心跳：status 用它区分「在看守」和「pid 还在但卡住了」。
        touch_beat(&beat);

        if !tunnel::gotatun_alive(paths) {
            let now = Instant::now();
            if retry_at.map(|at| now >= at).unwrap_or(true) {
                crate::log("gotatun 不在了，重建隧道");
                match tunnel::ensure_up(paths, &settings) {
                    Ok(()) => {
                        last_replay = Instant::now();
                        retry_at = None;
                    }
                    Err(e) => {
                        crate::log(&format!("重建失败：{e}"));
                        retry_at = Some(now + RETRY_AFTER_FAILURE);
                    }
                }
            }
        } else if last_replay.elapsed() >= REPLAY_EVERY {
            // 适配器被系统重置（驱动更新、休眠唤醒）时 peers 会丢，周期性重放整份
            // 配置兜住这种情况。代价是重放本身会替换 peer 列表、让客户端重新握手
            // 一次；实测无感，但如果以后嫌它吵，可以改成先 get 数一下对端个数、
            // 不匹配才重放。
            last_replay = Instant::now();
            if let Err(e) = tunnel::apply_config(paths, &settings) {
                crate::log(&format!("重放 peer 配置失败：{e}"));
            }
        }

        sleep(TICK);
    }
}

fn write_pid(path: &std::path::Path) -> Result<(), String> {
    fs::write(path, format!("{}\n", std::process::id()))
        .map_err(|e| format!("写不了 {}：{e}", path.display()))
}

/// 心跳只写内容不看内容，status 读 mtime。失败不致命：页面会把 guardian 报成
/// false，但看守本身仍继续跑（下一次覆盖写入可能就成功）。
fn touch_beat(path: &std::path::Path) {
    let _ = fs::write(path, b"1\n");
}
