//! WinTun：gotatun 在 Windows 上用的用户态 TUN 驱动。
//!
//! wintun.dll 不能从包里直接加载：gotatun 用 `--wintun <路径>` 指定它，而包解压
//! 后的目录可能不可写/被清理，所以把 dll 内嵌进 exe、首次运行时释放到
//! `data\wintun.dll`。许可证（WireGuard LLC 的 Prebuilt Binaries License）跟着
//! 一起落盘，分发时不能只给二进制不给许可。

use std::fs;
use std::path::PathBuf;

use crate::paths::Paths;

const WINTUN_DLL: &[u8] =
    include_bytes!("../../vendor/prebuilt/x86_64-pc-windows-msvc/wintun.dll");
const WINTUN_LICENSE: &str =
    include_str!("../../vendor/prebuilt/x86_64-pc-windows-msvc/LICENSE.txt");

/// 确保 `data\wintun.dll` 和许可证就位，返回 dll 的绝对路径（给 gotatun 的
/// `--wintun`）。已经在且长度对得上就复用：隧道跑着的时候这个文件是锁住的，
/// 重写会失败，而内容本来就一样。
pub fn ensure_files(paths: &Paths) -> Result<PathBuf, String> {
    paths.ensure_data_dir()?;
    let dll = paths.wintun_dll();
    let reusable = fs::metadata(&dll)
        .map(|meta| meta.len() as usize == WINTUN_DLL.len())
        .unwrap_or(false);
    if !reusable {
        fs::write(&dll, WINTUN_DLL).map_err(|e| {
            format!(
                "释放不了 {}：{e}（还开着的隧道会锁住它，先停服务再试）",
                dll.display()
            )
        })?;
    }

    let license = paths.wintun_license();
    let up_to_date = fs::read_to_string(&license)
        .map(|text| text == WINTUN_LICENSE)
        .unwrap_or(false);
    if !up_to_date {
        fs::write(&license, WINTUN_LICENSE)
            .map_err(|e| format!("写不了 {}：{e}", license.display()))?;
    }
    Ok(dll)
}
