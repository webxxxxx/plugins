//! 静态资源下载与去重。
//!
//! 页面里的 CSS、图片、脚本、字体等按类型写到 `assets/css`、`assets/img`、
//! `assets/js`、`assets/font`、`assets/media`、`assets/other`，文件名是
//! `<原文件名>-<URL 哈希><扩展>`，同一 URL 在一个任务里只下载一次。并发抓取时
//! 第二个线程会等第一个线程完成，失败结果也会缓存，避免对同一个坏地址反复发请求。
//!
//! 资源下载走独立的 HTTP 客户端，不复用 Lightpanda 的页面会话；因此需要登录
//! 才能拿到的资源可能失败，失败时页面保留原始绝对 URL（离线打开时仍指向线上）。

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use url::Url;

use super::css;
use crate::config::Config;
use svcd_plugin::Cancel;

#[derive(Clone, Debug)]
pub struct AssetRef {
    /// 相对任务输出根。
    pub rel: PathBuf,
}

pub trait AssetFetcher: Send + Sync {
    /// 下载并返回资源；`Ok(None)` 表示刻意跳过（例如关闭资源下载或循环引用）。
    fn fetch(&self, url: &Url, stack: &mut Vec<String>) -> Result<Option<AssetRef>, String>;
}

/// 测试与关闭资源下载时使用的空实现。
pub struct NoAssets;

impl AssetFetcher for NoAssets {
    fn fetch(&self, _url: &Url, _stack: &mut Vec<String>) -> Result<Option<AssetRef>, String> {
        Ok(None)
    }
}

#[derive(Clone)]
enum Slot {
    Downloading,
    Ready(AssetRef),
    Failed(String),
}

pub struct DiskAssets {
    root: PathBuf,
    agent: ureq::Agent,
    max_asset_bytes: u64,
    max_total_bytes: u64,
    total: AtomicU64,
    cache: Mutex<HashMap<String, Slot>>,
    ready: Condvar,
    cancel: Cancel,
}

impl DiskAssets {
    pub fn new(root: PathBuf, config: &Config, cancel: Cancel) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(config.asset_timeout_secs))
            .user_agent("lightpanda-offline/0.1 (+https://github.com/webxxxxx/plugins)")
            .build();
        Self {
            root,
            agent,
            max_asset_bytes: config.max_asset_bytes,
            max_total_bytes: config.max_total_bytes(),
            total: AtomicU64::new(0),
            cache: Mutex::new(HashMap::new()),
            ready: Condvar::new(),
            cancel,
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.total.load(Ordering::SeqCst)
    }

    /// 预先占用页面字节，保证页面和资源一起不超过任务总量上限。
    pub fn reserve_page(&self, size: u64) -> bool {
        self.reserve(size)
    }

    fn reserve(&self, size: u64) -> bool {
        let mut current = self.total.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(size);
            if next > self.max_total_bytes {
                return false;
            }
            match self
                .total
                .compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    fn kind(extension: &str) -> &'static str {
        match extension {
            ".css" => "css",
            ".js" | ".mjs" => "js",
            ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".avif" | ".svg" | ".ico" => "img",
            ".woff" | ".woff2" | ".ttf" | ".otf" | ".eot" => "font",
            ".mp4" | ".webm" | ".mp3" | ".ogg" | ".wav" => "media",
            _ => "other",
        }
    }

    fn asset_name(url: &Url, hash: &str, extension: &str) -> String {
        let last = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .unwrap_or("asset");
        let stem = last.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(last);
        let mut clean = String::new();
        for ch in stem.chars() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                clean.push(ch);
            } else {
                clean.push('_');
            }
        }
        let clean = clean.trim_matches(['.', '_']);
        let clean: String = clean.chars().take(48).collect();
        let clean = if clean.is_empty() {
            "asset".to_string()
        } else {
            clean
        };
        format!("{clean}-{hash}{extension}")
    }

    fn extension(url: &Url, content_type: Option<&str>) -> String {
        if let Some(name) = url.path().rsplit('/').next() {
            if let Some((_, extension)) = name.rsplit_once('.') {
                let extension = extension.to_ascii_lowercase();
                if !extension.is_empty()
                    && extension.len() <= 10
                    && extension.chars().all(|ch| ch.is_ascii_alphanumeric())
                {
                    return format!(".{extension}");
                }
            }
        }
        let mime = content_type
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let extension = match mime.as_str() {
            "text/css" => "css",
            "text/javascript" | "application/javascript" => "js",
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/svg+xml" => "svg",
            "font/woff" => "woff",
            "font/woff2" => "woff2",
            "application/pdf" => "pdf",
            _ => "bin",
        };
        format!(".{extension}")
    }

    fn download(&self, url: &Url, key: &str, stack: &mut Vec<String>) -> Result<AssetRef, String> {
        if self.cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let response = self
            .agent
            .get(url.as_str())
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(status, response) => {
                    format!("HTTP {status}: {}", response.status_text())
                }
                ureq::Error::Transport(error) => format!("请求失败: {error}"),
            })?;
        if !(200..300).contains(&response.status()) {
            return Err(format!("HTTP {}", response.status()));
        }
        let content_type = response.header("content-type").map(str::to_string);
        let mut bytes = Vec::new();
        let limit = self.max_asset_bytes.saturating_add(1);
        response
            .into_reader()
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("读取响应失败: {error}"))?;
        if bytes.len() as u64 > self.max_asset_bytes {
            return Err(format!("资源超过 {} 字节上限", self.max_asset_bytes));
        }

        let is_css = content_type
            .as_deref()
            .map(|value| value.to_ascii_lowercase().contains("text/css"))
            .unwrap_or(false)
            || url.path().to_ascii_lowercase().ends_with(".css");
        let digest = Sha256::digest(key.as_bytes());
        let hash = digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let extension = Self::extension(url, content_type.as_deref());
        let kind = Self::kind(&extension);
        let rel =
            PathBuf::from("assets")
                .join(kind)
                .join(Self::asset_name(url, &hash[..8], &extension));
        if is_css {
            let text = String::from_utf8_lossy(&bytes);
            let (rewritten, _) = css::rewrite(&text, url, &rel, self, stack);
            bytes = rewritten.into_bytes();
            if bytes.len() as u64 > self.max_asset_bytes {
                return Err(format!("CSS 改写后超过 {} 字节上限", self.max_asset_bytes));
            }
        }
        if !self.reserve(bytes.len() as u64) {
            return Err("任务写入总量超过 max_total_mib".to_string());
        }
        let absolute = self.root.join(&rel);
        if let Some(parent) = absolute.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {}: {error}", parent.display()))?;
        }
        fs::write(&absolute, &bytes)
            .map_err(|error| format!("写入 {}: {error}", absolute.display()))?;
        Ok(AssetRef { rel })
    }
}

impl AssetFetcher for DiskAssets {
    fn fetch(&self, url: &Url, stack: &mut Vec<String>) -> Result<Option<AssetRef>, String> {
        let key = super::urlmap::canonical(url).to_string();
        if stack.iter().any(|entry| entry == &key) {
            // CSS @import / url() 的循环引用：保留绝对 URL，不递归。
            return Ok(None);
        }
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            match cache.get(&key) {
                Some(Slot::Ready(asset)) => return Ok(Some(asset.clone())),
                Some(Slot::Failed(error)) => return Err(error.clone()),
                Some(Slot::Downloading) => {
                    cache = self
                        .ready
                        .wait(cache)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                None => {
                    cache.insert(key.clone(), Slot::Downloading);
                    break;
                }
            }
        }
        drop(cache);

        stack.push(key.clone());
        let result = self.download(url, &key, stack);
        stack.pop();

        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &result {
            Ok(asset) => {
                cache.insert(key, Slot::Ready(asset.clone()));
            }
            Err(error) => {
                cache.insert(key, Slot::Failed(error.clone()));
            }
        }
        self.ready.notify_all();
        result.map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    struct CountingAssets {
        calls: AtomicUsize,
    }

    impl AssetFetcher for CountingAssets {
        fn fetch(&self, url: &Url, _stack: &mut Vec<String>) -> Result<Option<AssetRef>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(AssetRef {
                rel: PathBuf::from(format!("assets/img/{}", url.path().trim_start_matches('/'))),
            }))
        }
    }

    #[test]
    fn a_fake_fetcher_is_usable_from_html_rewriting() {
        let counter = Arc::new(CountingAssets {
            calls: AtomicUsize::new(0),
        });
        let url = Url::parse("https://example.com/a.css").expect("url");
        let asset = counter
            .fetch(&url, &mut Vec::new())
            .expect("fetch")
            .expect("asset");
        assert_eq!(asset.rel, PathBuf::from("assets/img/a.css"));
        assert_eq!(counter.calls.load(Ordering::SeqCst), 1);
    }
}
