//! 页面下载：把离线站点目录或截图打包成宿主可下载的 blob。
//!
//! 浏览器拿不到插件数据目录里的绝对路径，所以这里生成一个临时 zip（或直接
//! 读单个 PNG），通过 `BlobWriter` 交给宿主的 `/api/v1/blob/<id>` 下载接口。

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use svcd_plugin::blob::{BlobWriter, MAX_BLOB_BYTES};
use svcd_plugin::ToolOutcome;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// 把目录打成 zip，返回临时文件路径。调用方负责删除。
pub fn zip_directory(root: &Path, temp_dir: &Path) -> Result<PathBuf, String> {
    let files = collect_files(root)?;
    zip_files(root, &files, temp_dir)
}

/// 把一组文件按相对 `root` 的路径打进 zip，返回临时文件路径。
pub fn zip_files(root: &Path, files: &[PathBuf], temp_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(temp_dir)
        .map_err(|error| format!("创建临时目录 {}: {error}", temp_dir.display()))?;
    let path = temp_dir.join(format!(
        "download-{}-{}.zip",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let file = File::create(&path).map_err(|error| format!("创建 {}: {error}", path.display()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut total = 0u64;
    for source in files {
        let relative = source
            .strip_prefix(root)
            .map_err(|_| format!("文件不在下载根目录内: {}", source.display()))?;
        let entry_name = relative.to_string_lossy().replace('\\', "/");
        if entry_name.is_empty() {
            continue;
        }
        let size = fs::metadata(source)
            .map_err(|error| format!("读取 {}: {error}", source.display()))?
            .len();
        total = total.saturating_add(size);
        if total > MAX_BLOB_BYTES {
            let _ = fs::remove_file(&path);
            return Err(format!(
                "离线包超过 {} 字节上限；请减少层数或关闭资源下载",
                MAX_BLOB_BYTES
            ));
        }
        zip.start_file(entry_name, options)
            .map_err(|error| format!("写入 zip 目录项: {error}"))?;
        let mut input = BufReader::new(
            File::open(source).map_err(|error| format!("打开 {}: {error}", source.display()))?,
        );
        std::io::copy(&mut input, &mut zip)
            .map_err(|error| format!("写入 zip {}: {error}", source.display()))?;
    }
    zip.finish()
        .map_err(|error| format!("完成 zip {}: {error}", path.display()))?;
    Ok(path)
}

/// 把单个文件交给宿主 blob；失败时清理临时文件。
pub fn blob_from_path(
    temp_dir: &Path,
    path: &Path,
    name: &str,
    mime_type: &str,
) -> Result<ToolOutcome, String> {
    let result = (|| -> Result<ToolOutcome, String> {
        let mut writer = BlobWriter::create_in(temp_dir, name, mime_type)?;
        let mut reader = BufReader::new(
            File::open(path).map_err(|error| format!("打开 {}: {error}", path.display()))?,
        );
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| format!("读取 {}: {error}", path.display()))?;
            if read == 0 {
                break;
            }
            writer.write_all(&buffer[..read])?;
        }
        Ok(writer.finish())
    })();
    let _ = fs::remove_file(path);
    result
}

fn collect_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    fn walk(directory: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
        let entries = fs::read_dir(directory)
            .map_err(|error| format!("读取目录 {}: {error}", directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("读取目录项: {error}"))?;
            let file_type = entry
                .file_type()
                .map_err(|error| format!("读取 {} 类型: {error}", entry.path().display()))?;
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                walk(&entry.path(), out)?;
            } else if file_type.is_file() {
                out.push(entry.path());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(root, &mut files)?;
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_keeps_relative_paths_and_removes_temp_file() {
        let root = std::env::temp_dir().join(format!("obscura-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a")).expect("root");
        fs::write(root.join("index.html"), b"<p>home</p>").expect("index");
        fs::write(root.join("a/b.html"), b"<p>deep</p>").expect("deep");
        let zip_path = zip_directory(&root, &root.join("tmp")).expect("zip");
        assert!(zip_path.is_file());
        let file = File::open(&zip_path).expect("open zip");
        let mut archive = zip::ZipArchive::new(file).expect("read zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).expect("entry").name().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec!["a/b.html", "index.html"]);
        let _ = fs::remove_dir_all(&root);
    }
}
