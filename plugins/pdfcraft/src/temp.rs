//! 宿主 temp 目录：`$SVCD_TEMP_DIR/incoming/`。
//!
//! 大结果的 blob 与 `render_preview` 的 PNG 都要落到 `incoming/` 再按 `$blobPath`
//! 交回（宿主只认这个子目录）。temp 不可写时给可读错误：说清是哪来的目录、试着写
//! 哪个文件、下一步怎么办，不静默失败。

use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

/// 宿主 temp 下唯一允许插件写入的子目录名。
pub const INCOMING_SUBDIR: &str = "incoming";

/// `SVCD_TEMP_DIR` 没设时的可读说明（blob 结果必须有它）。
pub fn missing_temp_message() -> String {
    format!(
        "拿不到宿主 temp 目录（SVCD_TEMP_DIR 未设置）：大结果的 blob 与 render_preview 的 PNG 要写到 <temp>/{INCOMING_SUBDIR}/ 再按 $blobPath 交回。\n下一步：确认插件是宿主拉起的（外面手工跑时用 SVCD_TEMP_DIR=... 指向一个可写目录）。"
    )
}

/// 解析并确认 `incoming/` 可写；不可写就返回可读错误。
pub fn incoming_dir(temp_dir: Option<&Path>) -> Result<PathBuf, String> {
    let Some(temp_dir) = temp_dir else {
        return Err(missing_temp_message());
    };
    let dir = temp_dir.join(INCOMING_SUBDIR);
    fs::create_dir_all(&dir).map_err(|error| {
        format!(
            "宿主 temp 目录不可写：建不出 {}：{error}。\n下一步：检查 SVCD_TEMP_DIR={} 是否可写、磁盘是否已满。",
            dir.display(),
            temp_dir.display()
        )
    })?;
    let probe = dir.join(format!(
        ".write-probe-{}-{}",
        process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    fs::write(&probe, b"ok").map_err(|error| {
        format!(
            "宿主 temp 目录不可写：往 {} 写探针文件失败：{error}。\n下一步：检查 SVCD_TEMP_DIR={} 的权限与剩余空间。",
            probe.display(),
            temp_dir.display()
        )
    })?;
    let _ = fs::remove_file(&probe);
    Ok(dir)
}
