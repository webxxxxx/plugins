//! 起始 URL 的 HTTP 重定向解析。
//!
//! Obscura 自己会跟随重定向，但它不会把最终 URL 告诉插件；如果按请求 URL
//! 落盘，重定向后的相对链接会算错。这里先用一个不自动跟随的 HTTP 客户端
//! 解析跳转链，最多 3 次，再把最终 URL 交给抓取器。

use std::collections::HashSet;
use std::time::Duration;

use url::Url;

/// 允许的最大重定向次数（Location 跳数）。
pub const MAX_REDIRECTS: usize = 3;

pub fn resolve(url: &Url, timeout: Duration) -> Result<Url, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(timeout)
        .redirects(0)
        .build();
    let mut current = url.clone();
    let mut seen = HashSet::new();
    seen.insert(current.to_string());
    for hop in 0..=MAX_REDIRECTS {
        let response = match agent
            .get(current.as_str())
            .set("Accept", "text/html,application/xhtml+xml")
            .call()
        {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(error) => return Err(format!("解析重定向 {current}: {error}")),
        };
        let status = response.status();
        if !(300..400).contains(&status) {
            return Ok(current);
        }
        if hop >= MAX_REDIRECTS {
            return Err(format!("重定向超过 {MAX_REDIRECTS} 次（停在 {current}）"));
        }
        let location = response
            .header("Location")
            .ok_or_else(|| format!("{current} 返回 {status} 但没有 Location"))?;
        let next = current
            .join(location)
            .map_err(|error| format!("重定向地址无效 {location:?}: {error}"))?;
        if !matches!(next.scheme(), "http" | "https") || next.host_str().is_none() {
            return Err(format!("重定向到不支持的地址: {next}"));
        }
        if !seen.insert(next.to_string()) {
            return Err(format!("重定向循环: {next}"));
        }
        current = next;
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_redirects_is_three() {
        assert_eq!(MAX_REDIRECTS, 3);
    }
}
