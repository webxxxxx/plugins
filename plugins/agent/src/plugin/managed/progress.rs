//! 托管开发回合的 worktree 进展指纹。
//!
//! 指纹只回答“这一段回合是否改动了工作区或产生了提交”，不判断改动质量。
//! git 不可用、目录缺失或命令失败时返回 None，调用方按“无进展”保守处理。

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn fnv1a_update_len(hash: u64, label: &str, bytes: &[u8]) -> u64 {
    let hash = fnv1a_update(hash, label.as_bytes());
    let hash = fnv1a_update(hash, &[0]);
    let hash = fnv1a_update(hash, &(bytes.len() as u64).to_le_bytes());
    fnv1a_update(hash, bytes)
}

fn hash_file(mut hash: u64, path: &Path) -> u64 {
    let Ok(mut file) = File::open(path) else {
        return hash;
    };
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let Ok(read) = file.read(&mut buffer) else {
            break;
        };
        if read == 0 {
            break;
        }
        hash = fnv1a_update(hash, &buffer[..read]);
    }
    hash
}

fn git_output(workspace: &str, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(output.stdout)
}

/// 读取 worktree 的稳定进展指纹；忽略会被 git 忽略的文件。
pub(crate) fn workspace_fingerprint(workspace: &str) -> Option<String> {
    if workspace.trim().is_empty() || !Path::new(workspace).is_dir() {
        return None;
    }
    let head = git_output(workspace, &["rev-parse", "HEAD"])?;
    let status = git_output(
        workspace,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    let diff = git_output(workspace, &["diff", "HEAD", "--binary"])?;
    let mut hash = FNV_OFFSET;
    hash = fnv1a_update_len(hash, "head", &head);
    hash = fnv1a_update_len(hash, "status", &status);
    hash = fnv1a_update_len(hash, "diff", &diff);
    for record in status.split(|byte| *byte == 0) {
        if !record.starts_with(b"?? ") {
            continue;
        }
        let path = PathBuf::from(String::from_utf8_lossy(&record[3..]).into_owned());
        let full = if path.is_absolute() {
            path
        } else {
            Path::new(workspace).join(path)
        };
        hash = fnv1a_update_len(hash, "untracked", full.to_string_lossy().as_bytes());
        hash = hash_file(hash, &full);
    }
    Some(format!("{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(workspace: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(args)
            .status()
            .expect("git status");
        assert!(status.success(), "git {args:?}");
    }

    fn repo() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir");
        run(temp.path(), &["init", "-q"]);
        run(temp.path(), &["config", "user.email", "agent@example.test"]);
        run(temp.path(), &["config", "user.name", "Agent Test"]);
        std::fs::write(temp.path().join("tracked.txt"), "one\n").expect("write");
        run(temp.path(), &["add", "tracked.txt"]);
        run(temp.path(), &["commit", "-q", "-m", "initial"]);
        temp
    }

    #[test]
    fn fingerprint_changes_for_tracked_edits_commits_and_untracked_content() {
        let temp = repo();
        let workspace = temp.path().to_string_lossy().into_owned();
        let initial = workspace_fingerprint(&workspace).expect("initial fingerprint");
        assert_eq!(initial, workspace_fingerprint(&workspace).expect("stable"));

        std::fs::write(temp.path().join("tracked.txt"), "two\n").expect("edit");
        let edited = workspace_fingerprint(&workspace).expect("edit fingerprint");
        assert_ne!(initial, edited);

        std::fs::write(temp.path().join("untracked.txt"), "draft\n").expect("untracked");
        let untracked = workspace_fingerprint(&workspace).expect("untracked fingerprint");
        assert_ne!(edited, untracked);
        std::fs::write(temp.path().join("untracked.txt"), "changed\n").expect("untracked edit");
        assert_ne!(
            untracked,
            workspace_fingerprint(&workspace).expect("untracked changed")
        );

        run(temp.path(), &["add", "tracked.txt"]);
        run(temp.path(), &["commit", "-q", "-m", "progress"]);
        assert_ne!(
            untracked,
            workspace_fingerprint(&workspace).expect("commit fingerprint")
        );
    }

    #[test]
    fn fingerprint_is_absent_outside_a_git_worktree() {
        assert_eq!(workspace_fingerprint(""), None);
        assert_eq!(workspace_fingerprint("Z:\\missing-agent-workspace"), None);
    }
}
