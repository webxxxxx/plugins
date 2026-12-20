//! 面板用的目录浏览：只枚举目录，不读文件内容；路径必须是绝对路径。
//! 这是显式由用户在面板里选择 Tracker 位置时的文件系统入口，不绑定某个 tracker 工作区。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::workspace::display_path;

const MAX_ENTRIES: usize = 500;
const PICK_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PickedDirectory {
    pub path: Option<String>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    /// 空串表示根列表（Windows 盘符 / Unix `/`）。
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}

pub fn list_directories(raw: Option<&str>) -> Result<DirectoryListing, String> {
    let trimmed = raw.unwrap_or("").trim();
    if trimmed.is_empty() {
        return root_listing();
    }
    if trimmed.contains('\0') {
        return Err("目录路径含非法字符".to_string());
    }
    let requested = Path::new(trimmed);
    if !requested.is_absolute() {
        return Err("目录路径必须是绝对路径".to_string());
    }
    let root = requested
        .canonicalize()
        .map_err(|error| format!("目录不存在或不可访问：{trimmed}（{error}）"))?;
    if !root.is_dir() {
        return Err(format!("不是目录：{trimmed}"));
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in fs::read_dir(&root).map_err(|error| format!("读取目录失败：{error}"))? {
        let item = match item {
            Ok(item) => item,
            Err(_) => continue,
        };
        let metadata = match item.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if !metadata.is_dir() {
            continue;
        }
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        entries.push(DirectoryEntry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: display_path(&item.path()),
        });
    }
    entries.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(DirectoryListing {
        path: display_path(&root),
        parent: root.parent().map(display_path),
        entries,
        truncated,
    })
}

fn initial_directory(raw: Option<&str>) -> Option<PathBuf> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() || !path.is_dir() {
        return None;
    }
    path.canonicalize().ok()
}

fn picked_result(text: &str) -> PickedDirectory {
    let trimmed = text.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        PickedDirectory {
            path: None,
            cancelled: true,
        }
    } else {
        PickedDirectory {
            path: Some(display_path(Path::new(trimmed))),
            cancelled: false,
        }
    }
}

/// 打开系统自带的文件夹选择器。Windows/ macOS/ Linux（zenity 或 kdialog）
/// 在交互会话中可用；服务会话或缺少桌面工具时返回错误，调用方回退到内置目录选择器。
pub fn pick_directory(
    initial: Option<&str>,
    temp_dir: Option<&Path>,
) -> Result<PickedDirectory, String> {
    let initial = initial_directory(initial);
    #[cfg(windows)]
    {
        pick_windows(initial.as_deref(), temp_dir)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = temp_dir;
        pick_macos(initial.as_deref())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = temp_dir;
        pick_linux(initial.as_deref())
    }
}

fn run_with_timeout(
    command: &mut Command,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动文件夹选择器失败：{error}"))?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("等待文件夹选择器超时".to_string());
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(error) => return Err(format!("等待文件夹选择器失败：{error}")),
        }
    };
    let mut out = Vec::new();
    if let Some(stream) = stdout.as_mut() {
        stream
            .read_to_end(&mut out)
            .map_err(|error| format!("读取文件夹选择器输出失败：{error}"))?;
    }
    let mut err = Vec::new();
    if let Some(stream) = stderr.as_mut() {
        stream
            .read_to_end(&mut err)
            .map_err(|error| format!("读取文件夹选择器错误失败：{error}"))?;
    }
    Ok((status, out, err))
}

#[cfg(windows)]
fn pick_windows(
    initial: Option<&Path>,
    temp_dir: Option<&Path>,
) -> Result<PickedDirectory, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if current_windows_session() == Some(0) {
        return Err(
            "当前进程运行在服务会话（Session 0），无法打开系统资源管理器文件夹选择器".to_string(),
        );
    }
    let temp = temp_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&temp).map_err(|error| format!("创建临时目录失败：{error}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let base = format!("deck-picker-{}-{stamp}", std::process::id());
    let script_path = temp.join(format!("{base}.ps1"));
    let result_path = temp.join(format!("{base}.txt"));
    let script = windows_picker_script();
    let cleanup = |script: &Path, result: &Path| {
        let _ = fs::remove_file(script);
        let _ = fs::remove_file(result);
    };
    if let Err(error) = fs::write(&script_path, &script) {
        cleanup(&script_path, &result_path);
        return Err(format!("写入文件夹选择器脚本失败：{error}"));
    }
    let _ = fs::remove_file(&result_path);
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script_path)
        .arg(initial.map(display_path).unwrap_or_default())
        .arg(&result_path)
        .creation_flags(CREATE_NO_WINDOW);
    let outcome = run_with_timeout(&mut command, PICK_TIMEOUT);
    let text = fs::read_to_string(&result_path).unwrap_or_default();
    cleanup(&script_path, &result_path);
    match outcome {
        Ok((status, _out, err)) => {
            if !status.success() {
                let detail = String::from_utf8_lossy(&err);
                return Err(format!(
                    "系统文件夹选择器失败（退出码 {:?}）：{}",
                    status.code(),
                    detail.trim()
                ));
            }
            Ok(picked_result(&text))
        }
        Err(error) => Err(format!("打开系统文件夹选择器失败：{error}")),
    }
}

#[cfg(windows)]
fn windows_picker_script() -> String {
    format!(
        "\u{feff}{}",
        r#"$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.FolderBrowserDialog
$dialog.Description = '选择 Tracker 位置'
$dialog.ShowNewFolderButton = $true
$initial = $args[0]
if ($initial -and (Test-Path -LiteralPath $initial -PathType Container)) {
  $dialog.SelectedPath = $initial
}
$picked = ''
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
  $picked = $dialog.SelectedPath
}
[System.IO.File]::WriteAllText($args[1], $picked, [System.Text.Encoding]::UTF8)
"#
    )
}

#[cfg(windows)]
fn current_windows_session() -> Option<u32> {
    #[link(name = "kernel32")]
    extern "system" {
        fn ProcessIdToSessionId(dwProcessId: u32, pSessionId: *mut u32) -> i32;
    }
    let mut session = 0_u32;
    let ok = unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    (ok != 0).then_some(session)
}

#[cfg(target_os = "macos")]
fn pick_macos(initial: Option<&Path>) -> Result<PickedDirectory, String> {
    let initial_clause = initial
        .map(|path| {
            format!(
                " default location (POSIX file \"{}\")",
                display_path(path)
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            )
        })
        .unwrap_or_default();
    let script =
        format!("POSIX path of (choose folder with prompt \"选择 Tracker 位置\"{initial_clause})");
    let mut command = Command::new("osascript");
    command.args(["-e", &script]);
    match run_with_timeout(&mut command, PICK_TIMEOUT)? {
        (status, out, _err) if status.success() => {
            let text = String::from_utf8_lossy(&out).trim().to_string();
            Ok(picked_result(&text))
        }
        (status, _out, err) => {
            let detail = String::from_utf8_lossy(&err);
            if detail.contains("User canceled") || detail.contains("-128") {
                Ok(PickedDirectory {
                    path: None,
                    cancelled: true,
                })
            } else {
                Err(format!(
                    "系统文件夹选择器失败（退出码 {:?}）：{}",
                    status.code(),
                    detail.trim()
                ))
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn command_available(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn pick_linux(initial: Option<&Path>) -> Result<PickedDirectory, String> {
    let initial_text = initial.map(display_path);
    let mut failure = None;
    if command_available("zenity") {
        let mut zenity = Command::new("zenity");
        zenity.args([
            "--file-selection",
            "--directory",
            "--title=选择 Tracker 位置",
        ]);
        if let Some(path) = initial_text.as_deref() {
            zenity.arg(format!("--filename={path}/"));
        }
        match run_with_timeout(&mut zenity, PICK_TIMEOUT) {
            Ok((status, out, _err)) if status.success() => {
                return Ok(picked_result(&String::from_utf8_lossy(&out)));
            }
            Ok((status, _out, err)) if status.code() == Some(1) => {
                let detail = String::from_utf8_lossy(&err);
                let lowered = detail.to_lowercase();
                if detail.trim().is_empty() || lowered.contains("cancel") {
                    return Ok(PickedDirectory {
                        path: None,
                        cancelled: true,
                    });
                }
                failure = Some(format!("zenity 失败：{}", detail.trim()));
            }
            Ok((status, _out, err)) => {
                failure = Some(format!(
                    "zenity 失败（退出码 {:?}）：{}",
                    status.code(),
                    String::from_utf8_lossy(&err).trim()
                ));
            }
            Err(error) => failure = Some(format!("zenity 失败：{error}")),
        }
    }
    if command_available("kdialog") {
        let mut kdialog = Command::new("kdialog");
        kdialog.args(["--getexistingdirectory"]);
        if let Some(path) = initial_text.as_deref() {
            kdialog.arg(path);
        }
        kdialog.arg("--title").arg("选择 Tracker 位置");
        match run_with_timeout(&mut kdialog, PICK_TIMEOUT) {
            Ok((status, out, _err)) if status.success() => {
                return Ok(picked_result(&String::from_utf8_lossy(&out)));
            }
            Ok((status, _out, _err)) if status.code() == Some(1) => {
                return Ok(PickedDirectory {
                    path: None,
                    cancelled: true,
                });
            }
            Ok((status, _out, err)) => {
                failure = Some(format!(
                    "kdialog 失败（退出码 {:?}）：{}",
                    status.code(),
                    String::from_utf8_lossy(&err).trim()
                ));
            }
            Err(error) => failure = Some(format!("kdialog 失败：{error}")),
        }
    }
    Err(failure.unwrap_or_else(|| "没有可用的系统文件夹选择器（zenity/kdialog）".to_string()))
}

fn root_listing() -> Result<DirectoryListing, String> {
    let mut entries = Vec::new();
    #[cfg(windows)]
    {
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).is_dir() {
                entries.push(DirectoryEntry {
                    name: root.clone(),
                    path: root,
                });
            }
        }
    }
    #[cfg(not(windows))]
    {
        entries.push(DirectoryEntry {
            name: "/".to_string(),
            path: "/".to_string(),
        });
        if let Some(home) = std::env::var_os("HOME") {
            let path = display_path(Path::new(&home));
            if path != "/" {
                entries.push(DirectoryEntry {
                    name: "主目录".to_string(),
                    path,
                });
            }
        }
    }
    Ok(DirectoryListing {
        path: String::new(),
        parent: None,
        entries,
        truncated: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempRoot(std::path::PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-browse-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lists_only_directories_sorted_and_rejects_bad_paths() {
        let root = TempRoot::new("list");
        fs::create_dir_all(root.0.join("Beta")).expect("beta");
        fs::create_dir_all(root.0.join("alpha")).expect("alpha");
        fs::write(root.0.join("file.txt"), "x").expect("file");
        let listing = list_directories(Some(&root.0.display().to_string())).expect("list");
        assert_eq!(
            listing
                .parent
                .as_deref()
                .map(Path::new)
                .map(|path| path.is_dir()),
            Some(true)
        );
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "Beta"]
        );
        assert!(!listing.truncated);
        assert!(list_directories(Some("relative/path")).is_err());
        assert!(list_directories(Some(&root.0.join("file.txt").display().to_string())).is_err());
        let roots = list_directories(None).expect("roots");
        assert!(!roots.entries.is_empty());
    }

    #[test]
    fn picker_arguments_and_result_are_normalized() {
        let root = TempRoot::new("picker");
        fs::write(root.0.join("file.txt"), "x").expect("file");
        assert!(initial_directory(Some(&root.0.display().to_string())).is_some());
        assert!(initial_directory(Some(&root.0.join("file.txt").display().to_string())).is_none());
        assert!(initial_directory(Some("relative/path")).is_none());
        assert!(initial_directory(Some("")).is_none());
        assert_eq!(
            picked_result("\r\n  \n"),
            PickedDirectory {
                path: None,
                cancelled: true
            }
        );
        let picked = picked_result("D:\\work\\proj\n");
        assert!(!picked.cancelled);
        assert!(picked.path.is_some());
        let bom = picked_result("\u{feff}D:\\work\\proj");
        assert_eq!(
            bom.path
                .as_deref()
                .map(|path| path.trim_start_matches('\u{feff}')),
            Some("D:/work/proj")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_picker_script_is_utf8_with_bom_and_uses_folder_dialog() {
        let script = windows_picker_script();
        assert!(script.starts_with('\u{feff}'));
        assert!(script.contains("FolderBrowserDialog"));
        assert!(script.contains("WriteAllText"));
    }
}
