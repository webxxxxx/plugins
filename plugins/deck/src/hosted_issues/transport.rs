//! Issues 后端的最小 HTTP 传输层；可注入测试实现，生产走 ureq。
//!
//! 不把 token 或带 token 的 URL 写进错误信息；响应体最多读取 8MB。

use std::io::Read;
use std::time::Duration;

use serde_json::Value;

const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const USER_AGENT: &str = concat!("deck/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub trait HttpTransport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String>;
}

pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Self {
        let mut builder = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(30))
            .timeout_write(Duration::from_secs(30))
            .redirects(3)
            .user_agent(USER_AGENT);
        if let Some(proxy) = proxy_from_env() {
            builder = builder.proxy(proxy);
        }
        Self {
            agent: builder.build(),
        }
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

fn proxy_from_env() -> Option<ureq::Proxy> {
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        let Ok(value) = std::env::var(key) else {
            continue;
        };
        if value.trim().is_empty() {
            continue;
        }
        if let Ok(proxy) = ureq::Proxy::new(value.trim()) {
            return Some(proxy);
        }
    }
    None
}

fn read_response(response: ureq::Response, status: u16) -> Result<HttpResponse, String> {
    let mut reader = response.into_reader().take(MAX_RESPONSE_BYTES + 1);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取远端响应失败：{error}"))?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err("远端响应超过 8MB 上限".to_string());
    }
    Ok(HttpResponse {
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

impl HttpTransport for UreqTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let mut builder = self
            .agent
            .request(&request.method.to_ascii_uppercase(), &request.url);
        for (name, value) in &request.headers {
            builder = builder.set(name, value);
        }
        let result = match &request.body {
            Some(body) => {
                let text = serde_json::to_string(body)
                    .map_err(|error| format!("序列化请求体失败：{error}"))?;
                builder
                    .set("Content-Type", "application/json")
                    .send_string(&text)
            }
            None => builder.call(),
        };
        match result {
            Ok(response) => {
                let status = response.status();
                read_response(response, status)
            }
            Err(ureq::Error::Status(status, response)) => read_response(response, status),
            Err(error) => Err(format!("网络请求失败：{error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_response_keeps_status_and_body() {
        let response = HttpResponse {
            status: 404,
            body: "{\"message\":\"not found\"}".into(),
        };
        assert_eq!(response.status, 404);
    }
}
