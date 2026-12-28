//! A small static/preview HTTP server owned by the plugin.
//!
//! The host's `/plugin-ui/` proxy needs a short-lived token, which is fine for
//! the editor but awkward for "open this page on the LAN". This server listens
//! on all interfaces by default (override with `WEBXUI_PREVIEW_BIND`) and serves:
//!
//!   /                 page index
//!   /p/<name>         interactive preview (runtime, imported components)
//!   /aot/<name>       AOT-exported static HTML (inline CSS, no JS)
//!   /api/page/<name>  saved page JSON
//!   /api/components   built-in + imported component catalog
//!   /api/status       compile-stack status (cold/compiler/warm)
//!   /api/component/<name>  compiled client module + adapter + CSS
//!   /assets/* /rt/*   editor runtime chunks (shared with the editor)
//!
//! It is deliberately tiny (std TCP, one request per connection). Loopback
//! requests bypass auth; LAN requests need a valid host session and only pass
//! when the host itself requires authentication.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::assets;
use crate::components::Paths;
use crate::engine::Engine;
use crate::files;
use crate::pages;

pub struct Preview {
    pub base: String,
}

struct Ctx {
    paths: Paths,
    engine: Engine,
    base: String,
    /// AOT 导出产物位于宿主临时目录，由宿主按 svcd.conf 的临时文件策略回收。
    exports_dir: PathBuf,
    aot_cache: Mutex<HashMap<String, (u64, Vec<u8>)>>,
    /// 宿主页面通过 `?host=` 带来的宿主地址；预览页的 /api/v1 与
    /// /plugin-ui 请求经它反代，保证 PluginView iframe 仍是同源可操作 DOM。
    host_origin: Mutex<Option<String>>,
}

pub fn start(
    paths: Paths,
    engine: Engine,
    exports_dir: PathBuf,
) -> Result<Preview, String> {
    let explicit = std::env::var("WEBXUI_PREVIEW_BIND")
        .ok()
        .filter(|value| !value.is_empty());
    let (listener, bind) = match explicit {
        Some(bind) => (
            TcpListener::bind(&bind)
                .map_err(|error| format!("preview server bind {bind}: {error}"))?,
            bind,
        ),
        None => match TcpListener::bind("0.0.0.0:7788") {
            Ok(listener) => (listener, "0.0.0.0:7788".to_string()),
            Err(_) => (
                TcpListener::bind("0.0.0.0:0")
                    .map_err(|error| format!("preview server bind: {error}"))?,
                "0.0.0.0:0".to_string(),
            ),
        },
    };
    let addr = listener
        .local_addr()
        .map_err(|error| format!("preview server local_addr: {error}"))?;
    let host = bind
        .rsplit_once(':')
        .map(|(host, _)| host)
        .unwrap_or("127.0.0.1");
    let host = if host == "0.0.0.0" || host == "::" || host == "[::]" {
        "127.0.0.1"
    } else {
        host
    };
    let base = format!("http://{host}:{}", addr.port());
    let ctx = Arc::new(Ctx {
        paths,
        engine,
        base: base.clone(),
        exports_dir,
        aot_cache: Mutex::new(HashMap::new()),
        host_origin: Mutex::new(None),
    });
    thread::Builder::new()
        .name("webxui-preview".into())
        .spawn(move || accept_loop(listener, ctx))
        .map_err(|error| format!("spawn preview server: {error}"))?;
    Ok(Preview { base })
}

fn accept_loop(listener: TcpListener, ctx: Arc<Ctx>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let ctx = Arc::clone(&ctx);
                let _ = thread::Builder::new()
                    .name("webxui-preview-conn".into())
                    .spawn(move || handle(stream, ctx));
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn handle(mut stream: TcpStream, ctx: Arc<Ctx>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    while buffer.len() < 128 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if let Some(index) = buffer
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                {
                    header_end = Some(index + 4);
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let Some(header_end) = header_end else {
        return;
    };
    let text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = text.lines();
    let request = lines.next().unwrap_or("");
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let headers: Vec<(String, String)> = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_string(), value.trim().to_string()))
        })
        .collect();
    let header_value = |key: &str| -> Option<&str> {
        headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
    };
    let content_length = header_value("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let needs_body = method != "GET" && method != "HEAD";
    let total = header_end.saturating_add(content_length);
    if needs_body && content_length > 0 {
        if total > 64 * 1024 * 1024 {
            let _ = write_response(&mut stream, failure(413, "request body too large"), false, false);
            return;
        }
        while buffer.len() < total {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                Err(_) => return,
            }
        }
        if buffer.len() < total {
            return;
        }
    }
    let body: &[u8] = if needs_body && content_length > 0 {
        &buffer[header_end..total]
    } else {
        &[]
    };
    let (raw_path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = decode_percent(raw_path);
    let referer = header_value("referer").map(str::to_string);
    let gzip_ok = header_value("accept-encoding")
        .is_some_and(|value| value.to_ascii_lowercase().contains("gzip"));
    if method == "GET"
        && (path.starts_with("/p/") || path.starts_with("/aot/") || path.starts_with("/svelte/"))
    {
        remember_host_origin(&ctx, query, header_value("host"));
    }
    // 局域网请求必须带宿主的有效登录会话；静态运行资源与带 token 的 plugin-ui
    // 路径除外。宿主未启用认证时远程一概拒绝，避免把项目数据裸露到局域网。
    if stream
        .peer_addr()
        .map(|addr| !addr.ip().is_loopback())
        .unwrap_or(false)
        && needs_remote_auth(&path)
        && !remote_authorized(&ctx, header_value("cookie"))
    {
        let _ = write_response(
            &mut stream,
            failure(401, "authentication required"),
            false,
            false,
        );
        return;
    }
    let proxy_path = path.starts_with("/api/v1/") || path.starts_with("/plugin-ui/");
    if proxy_path {
        if !target.starts_with('/') {
            let _ = write_response(&mut stream, failure(400, "invalid request target"), false, false);
            return;
        }
        let origin = ctx
            .host_origin
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .unwrap_or_else(|| "http://127.0.0.1:8787".to_string());
        if proxy_request(&mut stream, &origin, method, target, &headers, body).is_err() {
            let _ = write_response(&mut stream, failure(502, "宿主接口不可达"), false, false);
        }
        return;
    }
    if method != "GET" && method != "HEAD" {
        let _ = write_response(
            &mut stream,
            response(
                405,
                "text/plain; charset=utf-8",
                b"method not allowed".to_vec(),
            ),
            false,
            false,
        );
        return;
    }
    let response = route(&ctx, &path, query, referer.as_deref());
    // AOT 导出 zip 下载完成就删掉临时包；同一份导出目录仍可给 /aot 预览用，
    // 预览文件由宿主临时目录策略定时回收。
    let remove_export = if method == "GET" && response.status == 200 {
        path.strip_prefix("/export/").and_then(|relative| {
            if relative.ends_with(".zip")
                && !relative.contains('/')
                && !relative.contains("..")
                && !relative.contains('\\')
            {
                Some(ctx.exports_dir.join(relative))
            } else {
                None
            }
        })
    } else {
        None
    };
    let _ = write_response(&mut stream, response, method == "HEAD", gzip_ok);
    if let Some(file) = remove_export {
        let _ = fs::remove_file(file);
    }
}

/// 从 `<a>?host=http%3A%2F%2F127.0.0.1%3A8787` 记住宿主地址；只接受本地回环，
/// 或与预览页同主机名的宿主（手机经局域网的预览），避免开放代理。
fn remember_host_origin(ctx: &Ctx, query: &str, request_host: Option<&str>) {
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key != "host" {
            continue;
        }
        if let Some(origin) = valid_host_origin(&decode_percent(value), request_host) {
            if let Ok(mut guard) = ctx.host_origin.lock() {
                *guard = Some(origin);
            }
        }
    }
}

fn valid_host_origin(raw: &str, request_host: Option<&str>) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed.strip_prefix("http://")?;
    let authority = rest.split('/').next()?;
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('?')
        || authority.contains('#')
    {
        return None;
    }
    let host = hostname_of(authority);
    let local = host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "[::1]";
    let same_host = request_host
        .map(hostname_of)
        .is_some_and(|request| !request.is_empty() && request.eq_ignore_ascii_case(host));
    (local || same_host).then(|| format!("http://{authority}"))
}

/// 去掉 host[:port] 里的端口；IPv6 字面量保留方括号。
fn hostname_of(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return &authority[..end + 2];
        }
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) => {
            host
        }
        _ => authority,
    }
}

/// 哪些路径对局域网请求必须校验宿主登录会话。
fn needs_remote_auth(path: &str) -> bool {
    !(path == "/health"
        || path == "/webxui.svg"
        || path == "/favicon.ico"
        || path == "/icons-sprite.svg"
        || path == "/icons-index.json"
        || path.starts_with("/assets/")
        || path.starts_with("/rt/")
        || path.starts_with("/plugin-ui/"))
}

fn remote_authorized(ctx: &Ctx, cookie: Option<&str>) -> bool {
    let Some(cookie) = cookie else {
        return false;
    };
    let origin = ctx
        .host_origin
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(|| "http://127.0.0.1:8787".to_string());
    let Some((status, body)) = host_auth_probe(&origin, cookie) else {
        return false;
    };
    let compact = body.replace([' ', '\n', '\r'], "");
    status == 200 && compact.contains("\"authRequired\":true")
}

/// 直接向宿主确认 Cookie 是否有效，并确认宿主处于“需要认证”的受保护状态。
fn host_auth_probe(origin: &str, cookie: &str) -> Option<(u16, String)> {
    let authority = origin
        .strip_prefix("http://")
        .unwrap_or(origin)
        .trim_end_matches('/');
    let addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let mut host = TcpStream::connect(addr).ok()?;
    let _ = host.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = host.set_write_timeout(Some(Duration::from_secs(3)));
    let request = format!(
        "GET /api/v1/auth HTTP/1.1\r\nHost: {authority}\r\nCookie: {cookie}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    host.write_all(request.as_bytes()).ok()?;
    host.flush().ok()?;
    let mut response = Vec::new();
    let mut limited = Read::by_ref(&mut host).take(16 * 1024);
    limited.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response);
    let status = text
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or("")
        .to_string();
    Some((status, body))
}

/// 把预览页的同源 `/api/v1` 与 `/plugin-ui` 请求转发给宿主，并流式回写响应
/// （SSE 事件流也能直通）。
fn proxy_request(
    stream: &mut TcpStream,
    origin: &str,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let authority = origin
        .strip_prefix("http://")
        .unwrap_or(origin)
        .trim_end_matches('/');
    let addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let mut host = TcpStream::connect(addr)?;
    let has_body = !body.is_empty() || (method != "GET" && method != "HEAD");
    let mut request = format!("{method} {target} HTTP/1.1\r\n");
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "origin" | "referer" | "connection" | "content-length"
        ) {
            continue;
        }
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str(&format!("Host: {authority}\r\n"));
    request.push_str(&format!("Origin: {origin}\r\n"));
    if has_body {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    host.write_all(request.as_bytes())?;
    if !body.is_empty() {
        host.write_all(body)?;
    }
    host.flush()?;
    let mut reader = host.try_clone()?;
    std::io::copy(&mut reader, stream)?;
    stream.flush()
}

struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    /// Sent as `Cache-Control`; content-hashed files may be cached forever.
    cache: &'static str,
    /// `Content-Disposition`；导出 zip 用 attachment，编辑器里点一下就下载。
    disposition: Option<String>,
    /// 已 gzip 时写 `Content-Encoding`。
    encoding: Option<&'static str>,
    /// 重定向目标；`/aot/<id>` 不带尾斜杠时补斜杠，保证相对资源路径正确。
    location: Option<String>,
}

fn response(status: u16, content_type: &'static str, body: Vec<u8>) -> Response {
    Response {
        status,
        content_type,
        body,
        cache: "no-store",
        disposition: None,
        encoding: None,
        location: None,
    }
}

fn redirect(location: String) -> Response {
    let mut result = response(302, "text/plain; charset=utf-8", Vec::new());
    result.location = Some(location);
    result
}

fn html(body: String) -> Response {
    response(200, "text/html; charset=utf-8", body.into_bytes())
}

fn json(value: serde_json::Value) -> Response {
    response(
        200,
        "application/json; charset=utf-8",
        value.to_string().into_bytes(),
    )
}

fn not_found(message: &str) -> Response {
    response(
        404,
        "text/plain; charset=utf-8",
        message.as_bytes().to_vec(),
    )
}

fn failure(status: u16, message: &str) -> Response {
    response(
        status,
        "text/plain; charset=utf-8",
        message.as_bytes().to_vec(),
    )
}

fn route(ctx: &Ctx, path: &str, query: &str, referer: Option<&str>) -> Response {
    if path.is_empty() || path == "/" {
        return index(ctx);
    }
    match path {
        "/health" => return response(200, "text/plain; charset=utf-8", b"ok".to_vec()),
        "/webxui.svg" | "/favicon.ico" => return serve_file(&ctx.paths.web, "webxui.svg"),
        _ => {}
    }
    if let Some(rest) = path.strip_prefix("/assets/") {
        return serve_file(&ctx.paths.web.join("editor").join("assets"), rest);
    }
    if let Some(rest) = path.strip_prefix("/rt/") {
        return serve_file(&ctx.paths.web.join("editor").join("rt"), rest);
    }
    if path == "/icons-sprite.svg" || path == "/icons-index.json" {
        return serve_file(&ctx.paths.web.join("editor"), path.trim_start_matches('/'));
    }
    // 导出包：只认 exports/<id>.zip；serve_file 已经拒绝 .. 与空段。
    if let Some(rest) = path.strip_prefix("/export/") {
        return serve_file(&ctx.exports_dir, rest);
    }
    // 导出网站的静态预览：/aot/<id>/<path>，缺省 index.html。
    // `/aot/<id>` 必须先补尾斜杠：否则页面里的 `./assets/...` 会解析到
    // `/aot/assets/...`，CSS 与脚本全部 404，页面看起来“没样式”。
    if let Some(rest) = path.strip_prefix("/aot/") {
        if !rest.is_empty() && !rest.contains('/') {
            return redirect(format!("/aot/{rest}/"));
        }
        let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if id.is_empty() || id.contains("..") {
            return not_found("invalid export");
        }
        let file = if tail.is_empty() { "index.html" } else { tail };
        return serve_export_file(&ctx.exports_dir.join(id), file);
    }
    if let Some(rest) = path.strip_prefix("/svelte/") {
        if !rest.is_empty() && !rest.contains('/') {
            return redirect(format!("/svelte/{rest}/"));
        }
        let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if id.is_empty() || id.contains("..") || id.contains('/') {
            return not_found("invalid project");
        }
        let workspace = match crate::workbench::project_workspace(&ctx.paths, id) {
            Ok(workspace) => workspace,
            Err(_) => return not_found("unknown project"),
        };
        let file = if tail.is_empty() { "index.html" } else { tail };
        return serve_file(&workspace.join("webxui").join("dist"), file);
    }
    if let Some(rest) = path.strip_prefix("/f/") {
        return serve_project_asset(ctx, rest);
    }
    if path.starts_with("/p/") {
        // 页面嵌自己：iframe 里再加载同一个 /p/<name> 会无限套娃。用上一跳的
        // Referer 认出直接自嵌，给一个能看懂的占位页而不是继续递归。
        if let Some(referer_path) = referer.and_then(path_of_url) {
            if decode_percent(&referer_path) == path {
                let name = escape(path.trim_start_matches("/p/"));
                return response(
                    200,
                    "text/html; charset=utf-8",
                    format!(
                        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"/>\
<title>不能嵌入自身</title><style>body{{margin:0;display:grid;place-items:center;min-height:100vh;\
font:14px/1.6 system-ui,-apple-system,\"Segoe UI\",\"Microsoft YaHei\",sans-serif;color:#475467;background:#f8fafc}}\
div{{max-width:420px;padding:24px;border:1px dashed #cbd5e1;border-radius:12px;background:#fff}}\
h1{{font-size:15px;margin:0 0 6px;color:#b42318}}p{{margin:0}}</style></head><body><div>\
<h1>页面不能嵌入自身</h1><p>「{name}」里又嵌入了「{name}」。把 Embed 的 src 改成别的页面，或删掉这个 Embed。</p></div></body></html>",
                        name = name
                    )
                    .into_bytes(),
                );
            }
        }
        return serve_file(&ctx.paths.web.join("preview"), "preview.html");
    }
    if let Some(rest) = path.strip_prefix("/aot/") {
        return aot(ctx, rest);
    }
    if let Some(rest) = path.strip_prefix("/api/page/") {
        return api_page(ctx, rest, query);
    }
    if path == "/api/components" {
        return api_components(ctx);
    }
    if path == "/api/status" {
        return api_status(ctx);
    }
    if let Some(rest) = path.strip_prefix("/api/component/") {
        return api_component(ctx, rest);
    }
    not_found("not found")
}

fn index(ctx: &Ctx) -> Response {
    let pages = pages::list(&ctx.paths);
    let mut rows = String::new();
    if pages.is_empty() {
        rows.push_str("<p class=\"empty\">还没有保存的页面。在编辑器里点「保存页面」。</p>");
    }
    for page in &pages {
        let name = page
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let title = page
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(name);
        let revision = page
            .get("revision")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        rows.push_str(&format!(
            "<tr><td><a href=\"/p/{name}\">{title}</a></td><td><code>{name}</code></td><td>r{revision}</td><td><a href=\"/aot/{name}\">AOT</a></td></tr>",
            name = escape(name),
            title = escape(title),
        ));
    }
    let body = format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"/><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"/><title>WebxUI 预览</title>\
<style>body{{margin:0;background:#f6f7f9;color:#111827;font:14px/1.6 system-ui,-apple-system,\"Segoe UI\",\"Microsoft YaHei\",sans-serif}}\
main{{max-width:760px;margin:0 auto;padding:40px 24px}}h1{{font-size:20px;margin:0 0 4px}}p.lead{{color:#5c6370;margin:0 0 24px}}\
table{{width:100%;border-collapse:collapse;background:#fff;border:1px solid #e5e7eb;border-radius:12px;overflow:hidden}}\
th,td{{text-align:left;padding:10px 14px;border-bottom:1px solid #e5e7eb}}th{{font-size:12px;color:#5c6370;font-weight:600}}\
tr:last-child td{{border-bottom:0}}a{{color:#2563eb;text-decoration:none}}a:hover{{text-decoration:underline}}\
code{{background:#eef1f5;padding:1px 5px;border-radius:5px}}p.empty{{color:#5c6370}}footer{{margin-top:18px;color:#5c6370;font-size:12px}}</style></head>\
<body><main><h1>WebxUI 预览</h1><p class=\"lead\">已保存页面 · 直接打开即可预览；AOT 是静态导出。</p>\
<table><thead><tr><th>页面</th><th>名称</th><th>版本</th><th>导出</th></tr></thead><tbody>{rows}</tbody></table>\
<footer>服务地址 {base} · 数据目录 pages/</footer></main></body></html>",
        rows = rows,
        base = escape(&ctx.base),
    );
    html(body)
}

fn aot(ctx: &Ctx, raw_name: &str) -> Response {
    let name = raw_name.trim_matches('/');
    let page = match pages::get(&ctx.paths, name) {
        Ok(page) => page,
        Err(error) => return not_found(&error),
    };
    let revision = page
        .get("revision")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if let Ok(cache) = ctx.aot_cache.lock() {
        if let Some((cached_revision, body)) = cache.get(name) {
            if *cached_revision == revision {
                return response(200, "text/html; charset=utf-8", body.clone());
            }
        }
    }
    let snapshot = match page.get("snapshot") {
        Some(snapshot) => snapshot.to_string(),
        None => return failure(500, "page has no snapshot"),
    };
    let title = page.get("title").and_then(serde_json::Value::as_str);
    let responsive = page.get("responsive").map(serde_json::Value::to_string);
    let tokens = page.get("tokens").map(serde_json::Value::to_string);
    match ctx
        .engine
        .render_with(&snapshot, title, responsive.as_deref(), tokens.as_deref())
    {
        Ok(output) => {
            let body = output.html.into_bytes();
            if let Ok(mut cache) = ctx.aot_cache.lock() {
                cache.insert(name.to_string(), (revision, body.clone()));
            }
            response(200, "text/html; charset=utf-8", body)
        }
        Err(error) => failure(500, &format!("AOT render failed: {error}")),
    }
}

fn api_page(ctx: &Ctx, raw_name: &str, query: &str) -> Response {
    let name = raw_name.trim_matches('/');
    let requested_file = query_param(query, "file");
    let page = if let Some(file_id) = requested_file {
        files::get(&ctx.paths, &file_id).ok().and_then(|file| {
            file.get("pages")
                .and_then(serde_json::Value::as_array)
                .and_then(|pages| {
                    pages
                        .iter()
                        .find(|page| {
                            page.get("name").and_then(serde_json::Value::as_str) == Some(name)
                        })
                        .cloned()
                })
        })
    } else {
        files::find_page(&ctx.paths, name).or_else(|| pages::get(&ctx.paths, name).ok())
    };
    match page {
        Some(page) => json(page),
        None => not_found(&format!("页面不存在：{name}")),
    }
}

/// 取 `a=1&b=2` 里的参数值（已 percent decode）。
fn query_param(query: &str, key: &str) -> Option<String> {
    for part in query.split('&') {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        if decode_percent(name) == key {
            return Some(decode_percent(value));
        }
    }
    None
}

fn api_components(ctx: &Ctx) -> Response {
    // The preview page only needs imported components; `components` also lists
    // built-ins, which the runtime bundle already knows.
    match ctx.engine.list() {
        Ok(list) => json(serde_json::json!({
            "builtin": list.builtin,
            "imported": list.imported,
        })),
        Err(error) => failure(500, &format!("components failed: {error}")),
    }
}

/// 编译栈状态：`serverReady` 为真表示 SSR/导出那一层也已经装好，下一次渲染
/// 不再付冷启动的钱。诊断「预览怎么这么慢」时先看这里。
fn api_status(ctx: &Ctx) -> Response {
    let status = ctx.engine.status();
    json(serde_json::json!({
        "base": ctx.base,
        "ready": status.ready,
        "serverReady": status.server_ready,
        "components": status.components,
        "renders": status.renders,
        "lastMs": status.last_ms,
        "lastError": status.last_error,
    }))
}

fn api_component(ctx: &Ctx, raw_name: &str) -> Response {
    let name = raw_name.trim_matches('/');
    let runtime_base = format!("{}/rt/", ctx.base);
    match ctx.engine.module(name, &runtime_base) {
        Ok(module) => json(serde_json::json!({
            "name": name,
            "implementation": module.implementation,
            "adapter": module.adapter,
            "css": module.css,
        })),
        Err(message) => not_found(&message),
    }
}

/// /f/<id>/assets/<stored> and /f/<id>/versions/<n>/assets/<stored>.
/// Stored names are content-addressed; both live and frozen copies are
/// immutable, so they may be cached forever.
fn serve_project_asset(ctx: &Ctx, rest: &str) -> Response {
    let Some((root, stored)) = asset_target(&ctx.paths, rest) else {
        return not_found("invalid asset path");
    };
    let mut response = serve_file(&root, &stored);
    if response.status == 200 {
        response.cache = "public, max-age=31536000, immutable";
    }
    response
}

/// Resolve /<file>/assets/<stored> and /<file>/versions/<n>/assets/<stored>.
fn asset_target(paths: &Paths, rest: &str) -> Option<(PathBuf, String)> {
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [id, "assets", stored] => {
            if files::validate_id(id).is_err() || !assets::valid_stored(stored) {
                return None;
            }
            Some((
                files::file_root(paths, id).join("assets"),
                (*stored).to_string(),
            ))
        }
        [id, "versions", version, "assets", stored] => {
            if files::validate_id(id).is_err() || !assets::valid_stored(stored) {
                return None;
            }
            let version = version.parse::<u64>().ok()?;
            let resources = files::version_resources(paths, id, version);
            Some((
                assets::version_assets_dir(&resources),
                (*stored).to_string(),
            ))
        }
        _ => None,
    }
}

fn serve_file(root: &Path, relative: &str) -> Response {
    let mut path = root.to_path_buf();
    for segment in relative.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return not_found("invalid path");
        }
        path.push(segment);
    }
    match fs::read(&path) {
        Ok(body) => {
            let mut response = response(200, mime_for(&path), body);
            response.cache = cache_policy(relative);
            if path.extension().and_then(|ext| ext.to_str()) == Some("zip") {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("export.zip");
                response.disposition = Some(format!("attachment; filename=\"{name}\""));
            }
            response
        }
        Err(_) => not_found("not found"),
    }
}

/// `/aot/<id>/` 是内容寻址快照：同一 id 的字节不会再变，整棵目录可永久缓存。
/// 编辑后重新导出会换 id，所以缓存不会挡住新内容。
///
/// AOT 页面文件是 `aaabb.html`，但文档里的链接常写成页面名 `aaabb`；静态
/// 服务器补一次扩展名，硬导航（没有软路由）也能落到文件。
fn serve_export_file(root: &Path, relative: &str) -> Response {
    let mut response = serve_file(root, relative);
    if response.status == 404 {
        let fallback = if relative.ends_with('/') {
            format!("{relative}index.html")
        } else {
            let name = relative.rsplit('/').next().unwrap_or(relative);
            if name.contains('.') {
                String::new()
            } else {
                format!("{relative}.html")
            }
        };
        if !fallback.is_empty() {
            response = serve_file(root, &fallback);
        }
    }
    if response.status == 200 {
        response.cache = "public, max-age=31536000, immutable";
    }
    response
}

/// 构建产物的文件名带 8 位内容哈希（`index-BoTsInuw.js`），可以永久缓存；
/// 其余文件（`rt/*.js`、HTML、页面 JSON）必须每次回源，换了构建就换内容。
fn cache_policy(relative: &str) -> &'static str {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    let Some(dot) = name.rfind('.') else {
        return "no-cache";
    };
    let hash = name[..dot].rsplit('-').next().unwrap_or("");
    let hashed = hash.len() == 8
        && hash
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
    if hashed {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        _ => "application/octet-stream",
    }
}

fn is_compressible(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || content_type.starts_with("application/json")
        || content_type.starts_with("image/svg")
}

fn gzip(body: &[u8]) -> std::io::Result<Vec<u8>> {
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;
    // AOT 产物是静态文件、且导出目录已按 id 永久缓存，值得用最高压缩比换
    // 更小的首屏传输；一次压缩的 CPU 远小于网络/解析成本。
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(body)?;
    encoder.finish()
}

fn write_response(
    stream: &mut TcpStream,
    mut response: Response,
    head_only: bool,
    gzip_ok: bool,
) -> std::io::Result<()> {
    // 文本产物（运行时/组件 chunk/CSS/HTML）一律压：预览和 /aot 静态站点都走这里。
    if gzip_ok && response.body.len() >= 1024 && is_compressible(response.content_type) {
        if let Ok(compressed) = gzip(&response.body) {
            response.body = compressed;
            response.encoding = Some("gzip");
        }
    }
    let encoding = response
        .encoding
        .map(|value| format!("Content-Encoding: {value}\r\nVary: Accept-Encoding\r\n"))
        .unwrap_or_default();
    let reason = match response.status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "OK",
    };
    let disposition = response
        .disposition
        .as_ref()
        .map(|value| format!("Content-Disposition: {value}\r\n"))
        .unwrap_or_default();
    let location = response
        .location
        .as_ref()
        .map(|value| format!("Location: {value}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {}\r\n{}{}{}Connection: close\r\n\r\n",
        response.status,
        reason,
        response.content_type,
        response.body.len(),
        response.cache,
        disposition,
        location,
        encoding
    );
    stream.write_all(head.as_bytes())?;
    if !head_only {
        stream.write_all(&response.body)?;
    }
    stream.flush()
}

/// 从 Referer 的绝对 URL 里取 path；解析不了返回 None。
fn path_of_url(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, rest)| rest)?;
    let rest = rest.split_once('/').map(|(_, path)| format!("/{path}"))?;
    let path = rest.split(['?', '#']).next().unwrap_or("/");
    Some(path.to_string())
}

fn decode_percent(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashed_assets_are_cached_immutably() {
        assert_eq!(
            cache_policy("index-BoTsInuw.js"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(
            cache_policy("Button-CGmNnjeR.css"),
            "public, max-age=31536000, immutable"
        );
        // Runtime entries keep stable names across builds: never cache them.
        assert_eq!(cache_policy("svelte-a2ui.js"), "no-cache");
        assert_eq!(cache_policy("preview.html"), "no-cache");
    }

    #[test]
    fn export_snapshots_are_cached_immutably() {
        let root = std::env::temp_dir().join(format!(
            "webxui-export-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).expect("create export dir");
        std::fs::write(root.join("a.js"), "console.log(1)").expect("write asset");
        std::fs::write(root.join("page.html"), "<html>page</html>").expect("write page");
        std::fs::create_dir_all(root.join("nested")).expect("create nested dir");
        std::fs::write(root.join("nested/index.html"), "<html>nested</html>")
            .expect("write nested page");
        let response = serve_export_file(&root, "a.js");
        let missing = serve_export_file(&root, "missing.js");
        let page = serve_export_file(&root, "page");
        let nested = serve_export_file(&root, "nested/");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(response.status, 200);
        assert_eq!(response.cache, "public, max-age=31536000, immutable");
        assert_eq!(missing.status, 404);
        assert_eq!(page.status, 200, "无扩展名的页面链接要落到 .html");
        assert_eq!(nested.status, 200, "目录路径要落到 index.html");
    }

    #[test]
    fn asset_targets_split_live_and_version_paths() {
        let paths = Paths {
            web: PathBuf::new(),
            data: PathBuf::from("data"),
        };
        let (root, stored) = asset_target(&paths, "demo/assets/abc-logo.png").expect("live");
        assert_eq!(stored, "abc-logo.png");
        assert!(root.ends_with("files/demo/assets"));
        let (root, stored) =
            asset_target(&paths, "demo/versions/3/assets/abc-logo.png").expect("version");
        assert_eq!(stored, "abc-logo.png");
        assert!(root.ends_with("3.resources/assets"));
        assert!(asset_target(&paths, "demo/assets/../x.png").is_none());
        assert!(asset_target(&paths, "../assets/x.png").is_none());
        assert!(asset_target(&paths, "demo/versions/x/assets/x.png").is_none());
    }

    #[test]
    fn percent_decoding_and_path_rejection() {
        assert_eq!(decode_percent("/p/%E9%A6%96%E9%A1%B5"), "/p/首页");
        assert!(serve_file(Path::new("."), "../etc/passwd").status == 404);
        assert_eq!(
            mime_for(Path::new("x.js")),
            "text/javascript; charset=utf-8"
        );
    }
}

/// 给其它模块拼静态 HTML 时复用同一套转义。
pub(crate) fn escape_for_html(text: &str) -> String {
    escape(text)
}

/// 预览截图 provider 顺序：桌面 WebView2 → Obscura → 跳过（纯选择逻辑，便于测试）。
pub fn choose_preview_provider(desktop_available: bool, obscura_available: bool) -> Option<&'static str> {
    if desktop_available {
        Some("webview2")
    } else if obscura_available {
        Some("obscura")
    } else {
        None
    }
}

#[cfg(test)]
mod provider_tests {
    use super::choose_preview_provider;

    #[test]
    fn provider_prefers_desktop_then_obscura_then_skip() {
        assert_eq!(choose_preview_provider(true, true), Some("webview2"));
        assert_eq!(choose_preview_provider(false, true), Some("obscura"));
        assert_eq!(choose_preview_provider(true, false), Some("webview2"));
        assert_eq!(choose_preview_provider(false, false), None);
    }
}
