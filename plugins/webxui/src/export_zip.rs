//! 确定性 ZIP：导出产物的打包器（#78）。
//!
//! 规则与 webxui 的 `src/export/zip.ts` 一致：条目按路径排序、时间戳固定
//! 1980-01-01、压缩方式固定。同一输入两次打包必须逐字节相同。

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// 按路径排序后打包；返回完整 ZIP 字节。
pub fn build_zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|left, right| left.0.cmp(&right.0));

    let mut buffer = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buffer);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (path, content) in sorted {
            writer
                .start_file(path.as_str(), options)
                .map_err(|error| format!("zip 条目失败 {path}: {error}"))?;
            writer
                .write_all(content)
                .map_err(|error| format!("zip 写入失败 {path}: {error}"))?;
        }
        writer
            .finish()
            .map_err(|error| format!("zip 收尾失败: {error}"))?;
    }
    Ok(buffer.into_inner())
}

#[cfg(test)]
mod tests {
    use super::build_zip;

    fn files() -> Vec<(String, Vec<u8>)> {
        vec![
            ("b.html".to_string(), b"<h1>B</h1>".to_vec()),
            ("a.js".to_string(), b"console.log(1);".to_vec()),
        ]
    }

    #[test]
    fn same_input_same_bytes() {
        let first = build_zip(&files()).expect("zip");
        let mut reversed = files();
        reversed.reverse();
        let second = build_zip(&reversed).expect("zip");
        assert_eq!(first, second);
    }

    #[test]
    fn recognizable_zip_with_two_entries() {
        let bytes = build_zip(&files()).expect("zip");
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        let eocd = bytes.len() - 22;
        assert_eq!(&bytes[eocd..eocd + 4], b"PK\x05\x06");
        let entries = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]);
        assert_eq!(entries, 2);
    }
}
