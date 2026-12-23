//! 本机 git 辅助：为远端 Issues 后端推断仓库地址时，提供带 safe.directory
//! 覆盖的只读 git 调用；不再提供独立的本地 Git tracker 后端。

use std::path::Path;
use std::process::Command;

/// 服务进程（例如 Windows LocalSystem）可能以不同账户访问仓库；
/// 仅对当前工作区及其祖先生成 safe.directory 覆盖，避免修改用户全局 git 配置。
pub(crate) fn safe_directory_settings(cwd: &Path) -> Vec<String> {
    let canonical = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    canonical
        .ancestors()
        .map(crate::workspace::display_path)
        .filter(|path| !path.is_empty())
        .map(|path| format!("safe.directory={path}"))
        .collect()
}

pub(crate) fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    for setting in safe_directory_settings(cwd) {
        command.arg("-c").arg(setting);
    }
    let output = command
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 git：{error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {} 失败", args.join(" "))
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-git-test-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("temp root");
            Self { path }
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn safe_directory_settings_cover_subdirectory_repo_root() {
        let root = TempRoot::new("safe-dir");
        run_git(&root.path, &["-c", "init.defaultBranch=main", "init", "-q"]).expect("init");
        let nested = root.path.join("nested");
        fs::create_dir_all(&nested).expect("nested");
        let root_display =
            crate::workspace::display_path(&root.path.canonicalize().expect("canonical root"));
        let nested_display =
            crate::workspace::display_path(&nested.canonicalize().expect("canonical nested"));
        let settings = safe_directory_settings(&nested);
        assert!(
            settings.contains(&format!("safe.directory={root_display}")),
            "{settings:?}"
        );
        assert!(
            settings.contains(&format!("safe.directory={nested_display}")),
            "{settings:?}"
        );
        let toplevel = run_git(&nested, &["rev-parse", "--show-toplevel"]).expect("toplevel");
        let toplevel = PathBuf::from(toplevel.trim())
            .canonicalize()
            .expect("canonical toplevel");
        assert_eq!(toplevel, root.path.canonicalize().expect("canonical root"));
    }
}
