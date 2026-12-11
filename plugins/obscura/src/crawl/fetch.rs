//! 通过 Obscura 渲染页面。
//!
//! `obscura fetch --dump html` 会把 JavaScript 执行后的 DOM 打到 stdout；
//! 每次调用一个独立进程，线程数就是同时运行的 Obscura 实例数。
//!
//! 这里自己读管道而不是用 `Command::output()`：页面可能远大于预期，必须在
//! 超过上限时立刻杀掉子进程；还要支持取消（插件停止 / 页面超时）。

use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use url::Url;

use crate::config::Config;
use svcd_plugin::Cancel;

pub trait PageFetcher: Send + Sync {
    fn fetch_page(&self, url: &Url, max_bytes: usize, cancel: &Cancel) -> Result<Vec<u8>, String>;
}

pub struct ObscuraFetcher {
    binary: PathBuf,
    wait_until: String,
    wait_secs: u64,
    timeout: Duration,
    allow_private_network: bool,
}

impl ObscuraFetcher {
    pub fn new(binary: PathBuf, config: &Config) -> Self {
        Self {
            binary,
            wait_until: config.wait_until.clone(),
            wait_secs: config.wait_secs,
            timeout: Duration::from_secs(config.page_timeout_secs),
            allow_private_network: config.allow_private_network,
        }
    }

    fn capture(&self, url: &Url, max_bytes: usize, cancel: &Cancel) -> Result<Vec<u8>, String> {
        let mut command = Command::new(&self.binary);
        command
            .arg("fetch")
            .arg(url.as_str())
            .arg("--dump")
            .arg("html")
            .arg("--wait-until")
            .arg(&self.wait_until)
            .arg("--timeout")
            .arg(self.timeout.as_secs().to_string())
            .arg("--quiet");
        if self.wait_secs > 0 {
            command.arg("--wait").arg(self.wait_secs.to_string());
        }
        if self.allow_private_network {
            command.arg("--allow-private-network");
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("启动 Obscura {}: {error}", self.binary.display()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Obscura 没有 stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "Obscura 没有 stderr".to_string())?;
        let (out_tx, out_rx) = mpsc::channel();
        let (err_tx, err_rx) = mpsc::channel();
        let oversized = Arc::new(AtomicBool::new(false));
        let out_reader = match reader(stdout, max_bytes, out_tx, Some(Arc::clone(&oversized))) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("读取 Obscura stdout: {error}"));
            }
        };
        let err_reader = match reader(stderr, 64 * 1024, err_tx, None) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_reader.join();
                return Err(format!("读取 Obscura stderr: {error}"));
            }
        };

        let started = Instant::now();
        let mut killed = false;
        let mut timed_out = false;
        let mut oversize = false;
        let mut status = None;
        loop {
            if cancel.is_cancelled() {
                killed = true;
            } else if started.elapsed() >= self.timeout {
                timed_out = true;
                killed = true;
            }
            if !killed && oversized.load(Ordering::SeqCst) {
                oversize = true;
                killed = true;
            }
            if killed {
                let _ = child.kill();
                break;
            }
            match child.try_wait() {
                Ok(Some(finished)) => {
                    status = Some(finished);
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(40)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_reader.join();
                    let _ = err_reader.join();
                    return Err(format!("等待 Obscura: {error}"));
                }
            }
        }
        if killed {
            let _ = child.kill();
            let _ = child.wait();
        }
        let out = receive(&out_rx, out_reader);
        let err = receive(&err_rx, err_reader);
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        if timed_out {
            return Err(format!("页面渲染超过 {} 秒", self.timeout.as_secs()));
        }
        if oversize {
            return Err(format!("输出超过 {max_bytes} 字节上限"));
        }
        let Some(status) = status.or_else(|| child.try_wait().ok().flatten()) else {
            return Err("Obscura 没有返回退出状态".to_string());
        };
        let err = String::from_utf8_lossy(&err).trim().to_string();
        if !status.success() {
            let detail = if err.is_empty() {
                String::new()
            } else {
                format!(": {}", tail(&err, 2000))
            };
            return Err(format!(
                "Obscura 退出码 {}{detail}",
                status.code().unwrap_or(-1)
            ));
        }
        if out.is_empty() {
            let detail = if err.is_empty() {
                String::new()
            } else {
                format!(": {}", tail(&err, 2000))
            };
            return Err(format!("Obscura 没有输出 HTML{detail}"));
        }
        Ok(out)
    }
}

impl PageFetcher for ObscuraFetcher {
    fn fetch_page(&self, url: &Url, max_bytes: usize, cancel: &Cancel) -> Result<Vec<u8>, String> {
        self.capture(url, max_bytes, cancel)
    }
}

fn tail(text: &str, limit: usize) -> String {
    let characters: Vec<char> = text.chars().collect();
    if characters.len() <= limit {
        return text.to_string();
    }
    let skip = characters.len() - limit;
    format!("…{}", characters[skip..].iter().collect::<String>())
}

fn receive(rx: &Receiver<Result<Vec<u8>, io::Error>>, handle: thread::JoinHandle<()>) -> Vec<u8> {
    let _ = handle.join();
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(bytes)) => bytes,
        _ => Vec::new(),
    }
}

fn reader<R: Read + Send + 'static>(
    mut reader: R,
    limit: usize,
    tx: Sender<Result<Vec<u8>, io::Error>>,
    oversized: Option<Arc<AtomicBool>>,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("obscura-stdio".to_string())
        .spawn(move || {
            let mut bytes = Vec::new();
            let mut limited = reader.by_ref().take(limit as u64 + 1);
            let result = limited.read_to_end(&mut bytes);
            let result = match result {
                Ok(_) if bytes.len() > limit => {
                    if let Some(flag) = &oversized {
                        flag.store(true, Ordering::SeqCst);
                    }
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "pipe exceeds limit",
                    ))
                }
                other => other.map(|_| bytes),
            };
            let _ = tx.send(result);
        })
}
