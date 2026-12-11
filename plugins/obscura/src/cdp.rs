//! 通过 `obscura serve` 的 Chrome DevTools Protocol 截图。
//!
//! Obscura CLI 的 `--screenshot` 只有固定 1280×720 视口，拿不到整页，也不能
//! 指定视口尺寸。这里启动一个只监听 loopback 的临时 CDP 服务，用
//! `Emulation.setDeviceMetricsOverride` 设置视口，用
//! `Page.captureScreenshot` 的 `captureBeyondViewport` 拿整页 PNG。

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, Message, WebSocket};

use svcd_plugin::Cancel;
use url::Url;

use crate::config::Config;

/// 截图 PNG 的内存上限。整页 1920 宽截图通常只有几 MB，留足余量。
pub const MAX_SCREENSHOT_BYTES: usize = 32 * 1024 * 1024;

pub struct CdpScreenshotter {
    binary: PathBuf,
    font_dirs: Vec<PathBuf>,
    wait_until: String,
    wait_secs: u64,
    timeout: Duration,
    allow_private_network: bool,
}

impl CdpScreenshotter {
    pub fn new(binary: PathBuf, config: &Config, font_dirs: Vec<PathBuf>) -> Self {
        Self {
            binary,
            font_dirs,
            wait_until: config.wait_until.clone(),
            wait_secs: config.wait_secs,
            timeout: Duration::from_secs(config.page_timeout_secs.min(25)),
            allow_private_network: config.allow_private_network,
        }
    }

    /// `full=false` 只截视口；`full=true` 截整页。返回值都是 PNG 字节。
    pub fn capture(
        &self,
        url: &Url,
        width: u32,
        height: u32,
        full: bool,
        cancel: &Cancel,
    ) -> Result<Vec<u8>, String> {
        let deadline = Instant::now() + self.timeout;
        let (mut server, mut cdp, session_id) = self.open(url, width, height, deadline, cancel)?;
        let shot = cdp.call(
            "Page.captureScreenshot",
            json!({"format": "png", "captureBeyondViewport": full}),
            Some(&session_id),
            deadline,
            cancel,
        )?;
        let bytes = decode_shot(&shot)?;
        server.stop();
        Ok(bytes)
    }

    /// 滚动截图：按 clip 逐屏取，不再先截整页再切。
    ///
    /// 大页面（视频站、长列表）整页 `captureBeyondViewport` 可能超过宿主的
    /// 30 秒调用上限；逐屏只栅格化一屏，通常几秒内完成。返回的每张图已经
    /// 是最终尺寸，调用方不需要再解码整页 PNG。
    pub fn capture_scroll(
        &self,
        url: &Url,
        width: u32,
        height: u32,
        max_screens: u32,
        cancel: &Cancel,
    ) -> Result<Vec<ScrollShot>, String> {
        let deadline = Instant::now() + self.timeout;
        let (mut server, mut cdp, session_id) = self.open(url, width, height, deadline, cancel)?;
        let page_height = cdp
            .call(
                "Page.getLayoutMetrics",
                json!({}),
                Some(&session_id),
                deadline,
                cancel,
            )
            .ok()
            .and_then(|metrics| {
                metrics
                    .get("cssContentSize")
                    .or_else(|| metrics.get("contentSize"))
                    .and_then(|size| size.get("height"))
                    .and_then(Value::as_f64)
            })
            .unwrap_or(f64::from(height))
            .max(f64::from(height));
        let screens = ((page_height / f64::from(height)).ceil() as u32)
            .max(1)
            .min(max_screens.max(1));
        let mut shots = Vec::with_capacity(screens as usize);
        for index in 0..screens {
            let top = index * height;
            let remaining = page_height - f64::from(top);
            let slice_height = remaining.min(f64::from(height)).max(1.0).round() as u32;
            let shot = cdp.call(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "captureBeyondViewport": true,
                    "clip": {
                        "x": 0,
                        "y": top,
                        "width": width,
                        "height": slice_height,
                        "scale": 1,
                    },
                }),
                Some(&session_id),
                deadline,
                cancel,
            )?;
            shots.push(ScrollShot {
                bytes: decode_shot(&shot)?,
                height: slice_height,
            });
        }
        server.stop();
        Ok(shots)
    }

    /// Start the temp CDP server and navigate one page, stopping before the
    /// actual screenshot so both capture modes share the setup.
    fn open(
        &self,
        url: &Url,
        width: u32,
        height: u32,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<(Server, Cdp, String), String> {
        let mut server = self.start_server(deadline, cancel)?;
        let mut cdp = Cdp::connect(server.port, deadline, cancel)?;

        let target = cdp.call(
            "Target.createTarget",
            json!({"url": "about:blank"}),
            None,
            deadline,
            cancel,
        )?;
        let target_id = target
            .get("targetId")
            .and_then(Value::as_str)
            .ok_or_else(|| "Obscura 没有返回 targetId".to_string())?;
        let attached = cdp.call(
            "Target.attachToTarget",
            json!({"targetId": target_id, "flatten": true}),
            None,
            deadline,
            cancel,
        )?;
        let session_id = attached
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| "Obscura 没有返回 sessionId".to_string())?
            .to_string();

        cdp.call(
            "Page.enable",
            json!({}),
            Some(&session_id),
            deadline,
            cancel,
        )?;
        cdp.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": false,
            }),
            Some(&session_id),
            deadline,
            cancel,
        )?;
        let navigation = cdp.call(
            "Page.navigate",
            json!({"url": url.as_str(), "waitUntil": self.wait_until}),
            Some(&session_id),
            deadline,
            cancel,
        )?;
        if let Some(error) = navigation.get("errorText").and_then(Value::as_str) {
            if !error.is_empty() {
                return Err(format!("Obscura 导航失败: {error}"));
            }
        }
        if self.wait_secs > 0 {
            sleep_cancellable(Duration::from_secs(self.wait_secs), deadline, cancel)?;
        }
        Ok((server, cdp, session_id))
    }

    fn start_server(&self, deadline: Instant, cancel: &Cancel) -> Result<Server, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|error| format!("选择 Obscura CDP 端口: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("读取 Obscura CDP 端口: {error}"))?
            .port();
        drop(listener);

        let mut command = Command::new(&self.binary);
        command
            .arg("serve")
            .arg("--port")
            .arg(port.to_string())
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--quiet")
            .env(
                "OBSCURA_NAV_TIMEOUT_MS",
                self.timeout.as_millis().to_string(),
            )
            .env(
                "OBSCURA_FETCH_TIMEOUT_MS",
                self.timeout.as_millis().to_string(),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if self.allow_private_network {
            command.arg("--allow-private-network");
        }
        for dir in &self.font_dirs {
            command.arg("--font-dir").arg(dir);
        }
        let child = command
            .spawn()
            .map_err(|error| format!("启动 Obscura serve {}: {error}", self.binary.display()))?;
        let mut server = Server { child, port };
        server.wait_ready(deadline, cancel)?;
        Ok(server)
    }
}

struct Server {
    child: Child,
    port: u16,
}

impl Server {
    fn wait_ready(&mut self, deadline: Instant, cancel: &Cancel) -> Result<(), String> {
        let address = format!("127.0.0.1:{}", self.port);
        loop {
            if cancel.is_cancelled() {
                return Err("任务已取消".to_string());
            }
            if Instant::now() >= deadline {
                return Err("Obscura CDP 服务启动超时".to_string());
            }
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    return Err(format!(
                        "Obscura CDP 服务提前退出（{}）",
                        status.code().unwrap_or(-1)
                    ));
                }
                Ok(None) => {}
                Err(error) => return Err(format!("等待 Obscura CDP 服务: {error}")),
            }
            if TcpStream::connect_timeout(
                &address
                    .parse()
                    .map_err(|error| format!("解析 CDP 地址: {error}"))?,
                Duration::from_millis(200),
            )
            .is_ok()
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(80));
        }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One clip captured by [`CdpScreenshotter::capture_scroll`].
pub struct ScrollShot {
    pub bytes: Vec<u8>,
    pub height: u32,
}

fn decode_shot(shot: &Value) -> Result<Vec<u8>, String> {
    let data = shot
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "Obscura 没有返回截图数据".to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| format!("解码 Obscura 截图: {error}"))?;
    if bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(format!(
            "截图超过 {} 字节上限（实际 {}）",
            MAX_SCREENSHOT_BYTES,
            bytes.len()
        ));
    }
    Ok(bytes)
}

struct Cdp {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    fn connect(port: u16, deadline: Instant, cancel: &Cancel) -> Result<Self, String> {
        let url = format!("ws://127.0.0.1:{port}");
        let mut last = String::new();
        loop {
            if cancel.is_cancelled() {
                return Err("任务已取消".to_string());
            }
            if Instant::now() >= deadline {
                return Err(format!("连接 Obscura CDP 超时: {last}"));
            }
            match connect(url.as_str()) {
                Ok((socket, _response)) => {
                    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
                        stream
                            .set_read_timeout(Some(Duration::from_millis(300)))
                            .map_err(|error| format!("设置 CDP 超时: {error}"))?;
                    }
                    return Ok(Self { socket, next_id: 0 });
                }
                Err(error) => {
                    last = error.to_string();
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    fn call(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|error| format!("发送 CDP {method}: {error}"))?;
        loop {
            if cancel.is_cancelled() {
                return Err("任务已取消".to_string());
            }
            if Instant::now() >= deadline {
                return Err(format!("CDP {method} 超时"));
            }
            let message = match self.socket.read() {
                Ok(message) => message,
                Err(error) if is_timeout(&error) => continue,
                Err(error) => return Err(format!("读取 CDP {method}: {error}")),
            };
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(text.as_ref())
                        .map_err(|error| format!("解析 CDP {method}: {error}"))?;
                    if value.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        let detail = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("未知错误");
                        return Err(format!("CDP {method}: {detail}"));
                    }
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                Message::Ping(payload) => {
                    let _ = self.socket.send(Message::Pong(payload));
                }
                Message::Close(_) => return Err(format!("CDP {method}: 连接已关闭")),
                _ => {}
            }
        }
    }
}

fn is_timeout(error: &tungstenite::Error) -> bool {
    matches!(
        error,
        tungstenite::Error::Io(io_error)
            if matches!(io_error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
    )
}

fn sleep_cancellable(duration: Duration, deadline: Instant, cancel: &Cancel) -> Result<(), String> {
    let started = Instant::now();
    while started.elapsed() < duration {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        if Instant::now() >= deadline {
            return Err("截图等待超时".to_string());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
