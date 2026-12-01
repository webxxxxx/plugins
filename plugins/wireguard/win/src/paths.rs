//! 插件根目录与 data 下所有文件的路径。
//!
//! Windows 上宿主把插件装成两颗目录：
//!
//! ```text
//! <data>\plugins\wireguard\            <- 身份目录：data/、config/ 在这里（跨版本保留）
//! <data>\plugins\wireguard\1.2.13\     <- 版本目录：payload/bin/ 在这里（升级会换掉）
//! ```
//!
//! 宿主给钩子进程设的 `SVCD_PLUGIN_DIR` 指的是**身份目录**；payload 永远在 exe
//! 自己所在的那个版本目录里。两者分开算，不能拿身份目录去拼 payload/bin ——
//! 那会拼出 `<data>\plugins\wireguard\payload\bin\gotatun.exe`，装完找不到后端。
//!
//! 没有 `SVCD_PLUGIN_DIR`（手工调试、直接跑 exe）时，data 退回版本目录，和
//! shell 版 `${SVCD_PLUGIN_DIR:-$HERE/../../..}` 的行为一致。

use std::path::PathBuf;

/// 发布包里的映像名。`build.sh` 把 Cargo 产出的 `wireguard.exe` 改名成
/// `wg-tool.exe`（清单里 exec / lifecycle / hook 都指它），`tasklist` 报的也是
/// 这个名字，所以看守存活检查不能再写死 Cargo 的 bin 名。
pub fn image_name() -> String {
    std::env::current_exe()
        .ok()
        .map(|path| image_name_from(&path))
        .unwrap_or_else(|| "wg-tool.exe".to_string())
}

fn image_name_from(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "wg-tool.exe".to_string())
}

#[derive(Clone, Debug)]
pub struct Paths {
    /// 数据/配置的根：`SVCD_PLUGIN_DIR`，没有就是版本目录。
    root: PathBuf,
    /// 代码（payload）的根：永远是 exe 所在的版本目录。
    code: PathBuf,
}

impl Paths {
    pub fn discover() -> Result<Self, String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("拿不到自己的 exe 路径（{e}），也读不到 SVCD_PLUGIN_DIR"))?;
        // <version>\payload\bin\wireguard.exe：bin 的上一级是 payload，再上一级才是版本目录。
        let bin = exe
            .parent()
            .ok_or_else(|| format!("exe 路径没有目录部分：{}", exe.display()))?;
        let payload = bin
            .parent()
            .ok_or_else(|| format!("推不出版本目录（exe 在 {}）", exe.display()))?;
        let code = payload
            .parent()
            .ok_or_else(|| format!("推不出版本目录（exe 在 {}）", exe.display()))?;
        let root = match std::env::var_os("SVCD_PLUGIN_DIR") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => code.to_path_buf(),
        };
        Ok(Self::from_roots(root, code.to_path_buf()))
    }

    /// 两个根分开给：测试用它钉住「data 跟身份目录、payload 跟版本目录」。
    pub fn from_roots(root: impl Into<PathBuf>, code: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            code: code.into(),
        }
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

    /// 看守每轮的存活心跳。`status.guardian` 不只看 pid，还要看它是否在动：
    /// 卡在 netsh / 管道里的看守 pid 还在，但已经不是「在跑」。
    pub fn guardian_beat(&self) -> PathBuf {
        self.data().join("guardian.beat")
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

    /// 包里的后端：永远从 exe 所在的版本目录里找。
    pub fn gotatun_exe(&self) -> PathBuf {
        self.code.join("payload").join("bin").join("gotatun.exe")
    }

    pub fn ensure_data_dir(&self) -> Result<(), String> {
        let data = self.data();
        std::fs::create_dir_all(&data)
            .map_err(|e| format!("建不了数据目录 {}：{e}", data.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 宿主的真实布局：身份目录里放 data，版本目录里放 payload。
    #[test]
    fn payload_follows_the_version_dir_not_the_identity_dir() {
        let paths = Paths::from_roots(
            Path::new(r"D:\svcd\data\plugins\wireguard"),
            Path::new(r"D:\svcd\data\plugins\wireguard\1.2.13"),
        );
        assert_eq!(
            paths.gotatun_exe(),
            Path::new(r"D:\svcd\data\plugins\wireguard\1.2.13\payload\bin\gotatun.exe")
        );
        assert_eq!(
            paths.settings(),
            Path::new(r"D:\svcd\data\plugins\wireguard\data\settings")
        );
        assert_eq!(
            paths.guardian_pid(),
            Path::new(r"D:\svcd\data\plugins\wireguard\data\guardian.pid")
        );
    }

    /// 没有 SVCD_PLUGIN_DIR 时两个根是同一个（手工跑 exe）。
    #[test]
    fn both_roots_can_be_the_same_directory() {
        let root = Path::new(r"D:\tmp\wireguard");
        let paths = Paths::from_roots(root, root);
        assert_eq!(
            paths.gotatun_exe(),
            Path::new(r"D:\tmp\wireguard\payload\bin\gotatun.exe")
        );
        assert_eq!(paths.data(), Path::new(r"D:\tmp\wireguard\data"));
    }

    #[test]
    fn the_guardian_beat_sits_next_to_the_pid() {
        let paths = Paths::from_roots(Path::new(r"D:\svcd\plugins\wireguard"), Path::new(r"D:\v"));
        assert_eq!(
            paths.guardian_beat(),
            Path::new(r"D:\svcd\plugins\wireguard\data\guardian.beat")
        );
    }

    #[test]
    fn the_image_name_follows_the_shipped_file_name() {
        assert_eq!(
            image_name_from(Path::new(r"D:\svcd\payload\bin\wg-tool.exe")),
            "wg-tool.exe",
            "build.sh renames wireguard.exe; tasklist reports wg-tool.exe"
        );
        assert_eq!(image_name_from(Path::new("")), "wg-tool.exe");
    }
}
