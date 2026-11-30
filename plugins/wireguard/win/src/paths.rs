//! 插件根目录与 data 下所有文件的路径。
//!
//! 宿主把包解到 `<插件目录>`，可执行文件在 `<插件目录>\payload\bin\wireguard.exe`。
//! 同一个二进制既是生命周期入口、看守进程，也是能力钩子，所以路径只在这里定义一次。
//!
//! 优先认 `SVCD_PLUGIN_DIR`（宿主为每个钩子进程设的），没有才从 exe 反推。反推是
//! 为了手工调试时可直接跑 `payload\bin\wireguard.exe status`。

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    pub fn discover() -> Result<Self, String> {
        if let Some(dir) = std::env::var_os("SVCD_PLUGIN_DIR") {
            let dir = PathBuf::from(dir);
            if !dir.as_os_str().is_empty() {
                return Ok(Self { root: dir });
            }
        }
        let exe = std::env::current_exe()
            .map_err(|e| format!("拿不到自己的 exe 路径（{e}），也读不到 SVCD_PLUGIN_DIR"))?;
        // <root>\payload\bin\wireguard.exe：bin 的上一级是 payload，再上一级才是插件根。
        let bin = exe
            .parent()
            .ok_or_else(|| format!("exe 路径没有目录部分：{}", exe.display()))?;
        let payload = bin
            .parent()
            .ok_or_else(|| format!("推不出插件根（exe 在 {}）", exe.display()))?;
        let root = payload
            .parent()
            .ok_or_else(|| format!("推不出插件根（exe 在 {}）", exe.display()))?;
        Ok(Self {
            root: root.to_path_buf(),
        })
    }

    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    /// 1.0 的配置：只在 settings 还不存在时读一次，做升级迁移。
    pub fn config(&self) -> PathBuf {
        self.root.join("config")
    }

    pub fn settings(&self) -> PathBuf {
        self.data().join("settings")
    }

    pub fn peers(&self) -> PathBuf {
        self.data().join("peers.tsv")
    }

    pub fn wg_dir(&self) -> PathBuf {
        self.data().join("wg")
    }

    pub fn server_key(&self) -> PathBuf {
        self.wg_dir().join("server.key")
    }

    pub fn server_pub(&self) -> PathBuf {
        self.wg_dir().join("server.pub")
    }

    pub fn gotatun_pid(&self) -> PathBuf {
        self.data().join("gotatun.pid")
    }

    pub fn guardian_pid(&self) -> PathBuf {
        self.data().join("guardian.pid")
    }

    /// gotatun 自己写的日志（`--log`）。每次重建隧道会先删掉，只留这一次的。
    pub fn gotatun_log(&self) -> PathBuf {
        self.data().join("gotatun.log")
    }

    /// gotatun 的 stdout/stderr。和 --log 分开写，免得两个句柄同时写一个文件时
    /// 截断和追加打架；进程在打开 --log 之前就失败时，错误只在这里。
    pub fn gotatun_err_log(&self) -> PathBuf {
        self.data().join("gotatun.err.log")
    }

    pub fn wintun_dll(&self) -> PathBuf {
        self.data().join("wintun.dll")
    }

    pub fn wintun_license(&self) -> PathBuf {
        self.data().join("wintun-LICENSE.txt")
    }

    pub fn gotatun_exe(&self) -> PathBuf {
        self.root.join("payload").join("bin").join("gotatun.exe")
    }

    pub fn ensure_data_dir(&self) -> Result<(), String> {
        let data = self.data();
        std::fs::create_dir_all(&data)
            .map_err(|e| format!("建不了数据目录 {}：{e}", data.display()))
    }
}
