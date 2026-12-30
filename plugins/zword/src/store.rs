//! store 目录清理：默认只清 sweep 中间产物，`force` 才删整库。
//!
//! 删除由**插件自己做**（不依赖上游 MCP 提供"清理"工具），位置固定在配置解析出的
//! 那个 store 目录里，按上游布局区分两类内容：
//!
//! - **sweep 中间产物**：`sweep`/`sweeps` 本身与 `sweep-…`、`sweep_…`、`sweep.…`
//!   这类带分隔符的派生名（大小写不敏感）——上游一次性 sweep（全量反编译导出/作业
//!   状态）产物，默认清理。**已对真机 v0.2.6 核对过**：真机 `start_sweep` 的中间产物
//!   落在 store 根一层的 `sweeps/<binary_id>/<sweep_id>/…`（其余顶层项是
//!   `objects`/`path-cache`/`staging`），`tests/real_engine.rs` 钉住了这条布局；上游
//!   将来若换目录名，默认清理会删不到并如实报告「没有 sweep 中间产物」，此时用
//!   `force` 删整库。
//! - **分析产物**：其余内容（二进制副本、索引等，上游内容寻址、可跨调用复用），
//!   默认保留；只有显式 `force` 才删整个 store 目录。
//!
//! 边界：只操作插件解析出的那个 store 目录，不看 `allow_roots`，也不接受参数指定
//! 别的路径；[`check_clear_target`] 另挡住文件系统根、包含包内引擎或宿主临时目录
//! 的路径（默认 store = `<插件 data>/zs` 一定通过）。删除逐顶层项进行，项与项之间
//! 响应宿主取消；删除失败（被占用、ACL 拒绝、路径不可写）不谎报成功，返回删了什么、
//! 剩下什么。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use svcd_plugin::CallCancel;

/// sweep 中间产物的名字主干（按小写比较）。
const SWEEP_PREFIX: &str = "sweep";
/// 上游把 sweep 产物收在一个目录里时用的名字。
const SWEEPS_DIR: &str = "sweeps";

/// 清理模式：默认只清 sweep 中间产物，`Force` 才删整库。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearMode {
    Sweep,
    Force,
}

impl ClearMode {
    /// 报错与返回体里用的模式名。
    pub fn label(self) -> &'static str {
        match self {
            ClearMode::Sweep => "sweep",
            ClearMode::Force => "force",
        }
    }
}

impl Default for ClearMode {
    fn default() -> Self {
        ClearMode::Sweep
    }
}

/// store 里被删掉的一项（名字 + 按文件大小估算的占用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    pub bytes: u64,
}

/// 一项没能删掉（名字 + 原因）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub name: String,
    pub reason: String,
}

/// 一次清理的结果。`ok()` 为假 = 没删干净（调用侧据此报错，不谎报成功）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClearOutcome {
    pub mode: ClearMode,
    /// store 目录当时是否存在（不存在不算失败：没东西可清）。
    pub store_existed: bool,
    /// 删掉的顶层项。
    pub removed: Vec<Removed>,
    /// 清理后仍留在 store 里的顶层项（原本就该保留的 + 没删掉的 + 取消后没动的）。
    pub kept: Vec<String>,
    /// 没能删掉的项与原因。
    pub failures: Vec<Failure>,
    /// 按文件大小估算的释放量。
    pub freed_bytes: u64,
    /// `Force` 删整库时，store 目录本身是否已被删掉。
    pub store_removed: bool,
    /// 删除途中被宿主取消（只删了一部分）。
    pub cancelled: bool,
}

impl ClearOutcome {
    /// 删干净了（没有失败项，也没有被中途取消）。
    pub fn ok(&self) -> bool {
        self.failures.is_empty() && !self.cancelled
    }
}

/// sweep 中间产物的判定（大小写不敏感）：`sweep`/`sweeps` 本身，或
/// `sweep-…`、`sweep_…`、`sweep.…`、`sweeps-…` 这类带分隔符的派生名。
/// 只是前缀相同不算（`sweepish` 不是 sweep 产物）。
fn is_sweep_artifact(name: &str) -> bool {
    let lowered = name.to_lowercase();
    for stem in [SWEEP_PREFIX, SWEEPS_DIR] {
        match lowered.strip_prefix(stem) {
            None => continue,
            Some("") => return true,
            Some(rest) if rest.starts_with(['-', '_', '.']) => return true,
            Some(_) => continue,
        }
    }
    false
}

/// 清理目标的边界检查（纯函数，便于单测）：只允许操作插件自己解析出的那个 store
/// 目录。拒绝相对路径、文件系统根，以及等于或包含包内引擎、宿主临时目录的路径。
pub fn check_clear_target(
    store: &Path,
    engine: &Path,
    temp_dir: Option<&Path>,
) -> Result<(), String> {
    if !store.is_absolute() {
        return Err(format!(
            "zword store 目录必须是绝对路径（是 {}）；请把 store_dir 改成绝对路径或留空用插件 data 下的默认目录",
            store.display()
        ));
    }
    if store.parent().is_none() || store.file_name().is_none() {
        return Err(format!(
            "拒绝清理文件系统根目录 {}：store_clear 只操作插件解析出的那个 store 目录；请把 store_dir 改成专用子目录（默认是插件 data 下的 zs）",
            store.display()
        ));
    }
    if contains_path(&resolve(store), &resolve(engine)) {
        return Err(format!(
            "拒绝清理 {}：它等于或包含包内引擎 {}，不是分析库 store 目录；请把 store_dir 改成专用子目录（默认是插件 data 下的 zs）",
            store.display(),
            engine.display()
        ));
    }
    if let Some(temp) = temp_dir {
        if contains_path(&resolve(store), &resolve(temp)) {
            return Err(format!(
                "拒绝清理 {}：它等于或包含宿主临时目录 {}，不是分析库 store 目录；请把 store_dir 改成专用子目录（默认是插件 data 下的 zs）",
                store.display(),
                temp.display()
            ));
        }
    }
    Ok(())
}

/// 清理 store：`Sweep` 只删 sweep 中间产物，`Force` 删整库（先逐项删，最后删目录
/// 本身，目录里还有东西时不会被误删）。项与项之间响应宿主取消。
pub fn clear(store: &Path, mode: ClearMode, cancel: &CallCancel) -> ClearOutcome {
    let mut outcome = ClearOutcome {
        mode,
        ..ClearOutcome::default()
    };
    let Some(entries) = read_top_level(store, &mut outcome) else {
        return outcome;
    };
    outcome.store_existed = true;
    for (name, path) in entries {
        if mode == ClearMode::Sweep && !is_sweep_artifact(&name) {
            outcome.kept.push(name);
            continue;
        }
        if cancel.is_cancelled() {
            // 取消后只如实报告，不继续删。
            outcome.cancelled = true;
            outcome.kept.push(name);
            continue;
        }
        let bytes = bytes_on_disk(&path);
        match remove_entry(&path) {
            Ok(()) => {
                outcome.freed_bytes += bytes;
                outcome.removed.push(Removed { name, bytes });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // 已经被别人删掉了：不算失败，也不虚报释放量。
                outcome.removed.push(Removed { name, bytes: 0 });
            }
            Err(error) => {
                outcome.kept.push(name.clone());
                outcome.failures.push(Failure {
                    name,
                    reason: failure_reason(&error),
                });
            }
        }
    }
    outcome.kept.sort();
    // 整库删除的最后一步：顶层项都删干净了才删目录本身（`remove_dir` 不会连内容一起删）。
    if mode == ClearMode::Force && outcome.ok() {
        match fs::remove_dir(store) {
            Ok(()) => outcome.store_removed = true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => outcome.store_removed = true,
            Err(error) => outcome.failures.push(Failure {
                name: display_name(store),
                reason: failure_reason(&error),
            }),
        }
    }
    outcome
}

/// store 根下的顶层项（按名字排序）。store 不存在 → `None`（不是错误）；读不到 →
/// 记一条 failure 再返回 `None`；个别项列不出来也记一条 failure（不瞒着）。
fn read_top_level(store: &Path, outcome: &mut ClearOutcome) -> Option<Vec<(String, PathBuf)>> {
    let entries = match fs::read_dir(store) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            outcome.store_existed = true;
            outcome.failures.push(store_failure(store, &error));
            return None;
        }
    };
    let mut items = Vec::new();
    let mut unreadable = 0usize;
    for entry in entries {
        match entry {
            Ok(entry) => items.push((
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )),
            Err(_) => unreadable += 1,
        }
    }
    if unreadable > 0 {
        outcome.store_existed = true;
        outcome.failures.push(Failure {
            name: display_name(store),
            reason: format!("有 {unreadable} 个目录项读不到，无法确认它们是否需要清理"),
        });
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    Some(items)
}

fn remove_entry(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_symlink() {
        // 链接只删链接本身。指向目录的符号链接/junction 在 Windows 上要用
        // `remove_dir`（不递归），Unix 上一律 `remove_file`。
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) => {
                if cfg!(windows) && path.is_dir() {
                    fs::remove_dir(path)
                } else {
                    Err(error)
                }
            }
        };
    }
    if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// 路径的占用字节数（递归累加文件大小；读不到的部分按 0 算，不因为量不到就不删）。
fn bytes_on_disk(path: &Path) -> u64 {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => return 0,
    };
    if metadata.is_file() {
        return metadata.len();
    }
    if !metadata.is_dir() || metadata.is_symlink() {
        return 0;
    }
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total += bytes_on_disk(&entry.path());
        }
    }
    total
}

fn store_failure(store: &Path, error: &io::Error) -> Failure {
    Failure {
        name: display_name(store),
        reason: failure_reason(error),
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// 把 `io::Error` 说成人话：占用 / ACL 拒绝 / 不可写各有一句判定。
fn failure_reason(error: &io::Error) -> String {
    let label = if is_busy(error) {
        "被其它进程占用"
    } else {
        match error.kind() {
            io::ErrorKind::PermissionDenied => "不可写或被拒绝（ACL/权限）",
            io::ErrorKind::NotFound => "已不存在",
            _ => "删除失败",
        }
    };
    format!("{label}：{error}")
}

fn is_busy(error: &io::Error) -> bool {
    match error.raw_os_error() {
        // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION
        Some(32) | Some(33) if cfg!(windows) => true,
        // EBUSY
        Some(16) if !cfg!(windows) => true,
        _ => false,
    }
}

/// `ancestor` 是否等于 `child` 或是它的上级目录（分隔符与大小写按平台归一）。
fn contains_path(ancestor: &Path, child: &Path) -> bool {
    let ancestor = path_key(ancestor);
    let child = path_key(child);
    if ancestor.is_empty() || child.is_empty() {
        return false;
    }
    child == ancestor || child.starts_with(&format!("{ancestor}/"))
}

fn path_key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    // `fs::canonicalize` 在 Windows 上带 `\\?\` 前缀，原始路径不带：比对前先剥掉，
    // 否则「真实路径 vs 原样路径」会永远不相等。
    if let Some(rest) = text.strip_prefix("//?/") {
        text = match rest.strip_prefix("unc/") {
            Some(unc) => format!("//{unc}"),
            None => rest.to_string(),
        };
    }
    let trimmed = text.trim_end_matches('/').to_string();
    if cfg!(windows) {
        trimmed.to_lowercase()
    } else {
        trimmed
    }
}

/// 尽量拿真实路径比对（Windows 的 8.3 短名与 junction 会绕开纯字符串判断）；
/// 路径还不存在时退回原样。
fn resolve(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_names_are_recognised_but_similar_prefixes_are_not() {
        for name in [
            "sweep",
            "sweeps",
            "SWEEPS",
            "sweep-aa11",
            "sweep_1.json",
            "sweep.state",
            "sweeps-job1",
        ] {
            assert!(is_sweep_artifact(name), "{name} 是 sweep 中间产物");
        }
        for name in [
            "sweepish",
            "binaries",
            "index.json",
            "artifacts",
            "sweepings",
        ] {
            assert!(!is_sweep_artifact(name), "{name} 是分析产物");
        }
    }

    #[test]
    fn verbatim_prefix_does_not_break_ancestor_comparison() {
        // `fs::canonicalize` 返回带 `\\?\` 前缀的真实路径，配置里的原始路径没有：
        // 两者混用时上级判断必须仍然成立（否则边界检查会被绕开）。
        let raw = if cfg!(windows) {
            PathBuf::from(r"C:\data\zs")
        } else {
            PathBuf::from("/data/zs")
        };
        let canonical = if cfg!(windows) {
            PathBuf::from(r"\\?\C:\data\zs\tmp")
        } else {
            PathBuf::from("/data/zs/tmp")
        };
        assert!(
            contains_path(&raw, &canonical),
            "原始上级路径 vs canonical 子路径要能判出包含关系"
        );
    }

    #[test]
    fn clear_target_rejects_roots_relative_paths_and_engine_ancestors() {
        let engine = if cfg!(windows) {
            PathBuf::from(r"C:\plugin\payload\bin\zword-mcp.exe")
        } else {
            PathBuf::from("/plugin/payload/bin/zword-mcp")
        };
        let root = if cfg!(windows) {
            PathBuf::from(r"C:\")
        } else {
            PathBuf::from("/")
        };
        let root_error = check_clear_target(&root, &engine, None).expect_err("根目录必须拒绝");
        assert!(root_error.contains("根目录"), "{root_error}");
        assert!(root_error.contains("zs"), "给出怎么改配置：{root_error}");

        let relative_error =
            check_clear_target(Path::new("zs"), &engine, None).expect_err("相对路径必须拒绝");
        assert!(relative_error.contains("绝对路径"), "{relative_error}");

        let engine_dir = engine.parent().expect("engine parent");
        let engine_error =
            check_clear_target(engine_dir, &engine, None).expect_err("包内引擎所在目录必须拒绝");
        assert!(engine_error.contains("包内引擎"), "{engine_error}");

        let temp = if cfg!(windows) {
            PathBuf::from(r"C:\temp\zword-incoming")
        } else {
            PathBuf::from("/tmp/zword-incoming")
        };
        let temp_ancestor = temp.parent().expect("temp parent").to_path_buf();
        let temp_error = check_clear_target(&temp_ancestor, &engine, Some(&temp))
            .expect_err("包含临时目录必须拒绝");
        assert!(temp_error.contains("宿主临时目录"), "{temp_error}");

        // 默认 store（插件 data 下的短路径子目录）一定通过检查。
        let store = if cfg!(windows) {
            PathBuf::from(r"D:\data\plugins\zword\data\zs")
        } else {
            PathBuf::from("/data/plugins/zword/data/zs")
        };
        check_clear_target(&store, &engine, Some(&temp)).expect("默认 store 目录通过");
    }
}
