//! 08 票：真机端到端验收补验 —— 用**真实**上游 `zword-mcp` 二进制（v0.2.6）。
//!
//! 07 票的端到端验收（`tests/acceptance.rs`）走的是 stub 引擎替身，因为当时拿不到
//! 真机二进制。这里换成本机随包的真实引擎（`package/payload/bin/zword-mcp(.exe)`，
//! 由 `scripts/prepare_payload.py` 按 `prebuild.json` 的 SHA-256 拉下来的那份），
//! 补齐规格「验收标准」里唯一没有真机证据的三条：
//!
//! - 装机形态下 `start`/`status`/8 个能力各成功调用一次且返回体是引擎原始 JSON
//!   （`status`/`binary_id`/`next_offset`/`next_call` 字段未被改写）；
//! - `status:"preparing"` 原样透传不当错误；错参与黑名单返回 `isError` 且不崩；
//! - `stop` 后无残留 `zword-mcp` 子进程；手工杀掉子进程后下一次调用自愈。
//!
//! 另外把 07 票留给真机的「上游对齐假设」逐条钉成断言（README 的「真机对齐结论」
//! 与 `zword-req-0001/spec` 的「对齐结论」就是这些断言的结论）。
//!
//! 宿主装配与协议客户端（`Installed`/`PluginProcess`）与 `tests/acceptance.rs` 共用
//! `tests/common/mod.rs`；两边只在「怎么观察随包引擎子进程」上不同：那边读 stub 的
//! 日志，这边读系统进程表（`process_alive`）与 `svcd.status` 报的 pid。
//!
//! 环境不满足（还没拉 payload）时这组用例**跳过并打印原因**，不让离线环境红：
//! 引擎在 → 真机断言跑；引擎不在 → 只留下 skip 事实。引擎位置默认是
//! `package/payload/bin/zword-mcp(.exe)`，可用 `ZWORD_REAL_ENGINE` 指到别处。

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use zword::config::ENGINE_FILE;

use common::{
    kill_process, manifest_capability, manifest_document, reply_error, reply_text, unique_suffix,
    Installed, PluginProcess,
};

/// 真机引擎版本（`prebuild.json` 与 `--version` 都该报这个）。
const ENGINE_VERSION: &str = "0.2.6";
/// 真机 v0.2.6 全量目录的工具数（`tools/list` 一次给全，不分页）。
const REAL_TOOL_COUNT: usize = 171;

/// 随包真机引擎路径：`ZWORD_REAL_ENGINE` 优先，否则仓库 `package/payload/bin/`。
fn real_engine_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ZWORD_REAL_ENGINE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("bin")
        .join(ENGINE_FILE);
    bundled.is_file().then_some(bundled)
}

/// 拿不到真机引擎时打印跳过原因并返回 `None`（用例直接返回，不算失败）。
fn engine_or_skip(test: &str) -> Option<PathBuf> {
    let engine = real_engine_path();
    if engine.is_none() {
        eprintln!(
            "[skip] {test}：拿不到真实 zword-mcp 二进制（先跑 scripts/prepare_payload.py \
             --platform <本机三元组> 拉 payload，或用 ZWORD_REAL_ENGINE 指定）"
        );
    }
    engine
}

/// 被分析的样本就是插件自己的可执行文件：真机上一定在，且不依赖系统盘里的样本。
fn sample_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_zword"))
}

/// 进程还在不在（`tasklist` / `ps`，不依赖任何插件内部状态）。
fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let filter = format!("PID eq {pid}");
        let output = Command::new("tasklist")
            .args(["/FI", &filter, "/NH"])
            .output()
            .expect("tasklist");
        let text = String::from_utf8_lossy(&output.stdout);
        text.contains(&pid.to_string())
    }
    #[cfg(not(windows))]
    {
        Command::new("ps")
            .args(["-p", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

fn wait_until<F>(timeout: Duration, mut check: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// 插件进程当前的真机引擎 pid。宿主协议里只有 `svcd.status` 的人话摘要报 pid
/// （没有结构化字段可问），所以从摘要里读 —— 这是测试唯一的观察通道。
fn engine_pid(plugin: &mut PluginProcess, id: u64) -> Option<u32> {
    let summary = plugin.status_summary(id);
    let marker = "pid ";
    let start = summary.find(marker)? + marker.len();
    let digits: String = summary[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// 能力返回的文本必须是引擎原样的 JSON 对象（插件不改写字段）。
fn reply_json(reply: &Value) -> Value {
    let text = reply_text(reply);
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("能力返回的不是引擎原始 JSON（{error}）：{text}"))
}

fn keys_of(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .unwrap_or_else(|| panic!("expected JSON object: {value}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

/// 并排比对用的键集合：去掉 `prepared`（它只报这次调用现建了哪些索引，取决于 store
/// 里索引是否已存在，不是插件会改写的字段）。
fn comparable_keys(value: &Value) -> Vec<String> {
    keys_of(value)
        .into_iter()
        .filter(|key| key != "prepared")
        .collect()
}

/// 上游 `list_store` 的 binaries 里有没有这个 binary_id（按 ID 排序，位置不固定）。
fn lists_binary(payload: &Value, binary_id: &str) -> bool {
    payload["binaries"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .any(|row| row["binary_id"].as_str() == Some(binary_id))
        })
        .unwrap_or(false)
}

/// 真机上一个可反编译的目标：`binary_id` 与 `address` 总是成对使用。
struct Target {
    binary_id: String,
    address: String,
}

/// 找一个可反编译的函数地址（真机 `find_function` 的真实结果）。
///
/// 样本是 Rust 构建出的可执行文件，符号被剥掉、只剩导入名；Windows PE 上导入名是
/// `FlsAlloc` 这类，所以按一组常见导入名找第一个 `decompilable: true` 的行。找不到
/// 就返回 `None`（用例跳过并说明原因，而不是把一个平台相关的前件当成失败）。
fn find_a_decompilable_target(plugin: &mut PluginProcess, sample: &Path) -> Option<Target> {
    for needle in ["FlsAlloc", "VirtualAlloc", "GetProcAddress", "CreateFile"] {
        let reply = plugin.call(
            100,
            "find_function",
            json!({"path": sample, "name": needle, "limit": 6}),
        );
        let payload = reply_json(&reply);
        let Some(binary_id) = payload["binary_id"].as_str() else {
            continue;
        };
        if let Some(matches) = payload["matches"].as_array() {
            for row in matches {
                if row["decompilable"] == json!(true) {
                    if let Some(address) = row["address"].as_str() {
                        return Some(Target {
                            binary_id: binary_id.to_string(),
                            address: address.to_string(),
                        });
                    }
                }
            }
        }
    }
    None
}

/// 直接对真机引擎开一个 MCP stdio 会话（不经插件），用来做并排比对与上游对齐。
struct EngineSession {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: u64,
    root: PathBuf,
}

impl EngineSession {
    fn open(tag: &str, engine: &Path, extra: &[&str]) -> EngineSession {
        let root = std::env::temp_dir().join(format!(
            "zword-engine-{}-{tag}-{}",
            std::process::id(),
            unique_suffix()
        ));
        let store = root.join("zs");
        let mut args: Vec<String> = vec![
            "--store".into(),
            store.to_string_lossy().into_owned(),
            "--call-budget-ms".into(),
            "5000".into(),
            "--no-local-session".into(),
            "--allow-path-open".into(),
        ];
        args.extend(extra.iter().map(|item| item.to_string()));
        let mut child = Command::new(engine);
        child
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = child.spawn().expect("spawn real engine");
        let stdin = child.stdin.take().expect("engine stdin");
        let stdout = child.stdout.take().expect("engine stdout");
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        EngineSession {
            child,
            stdin: Some(stdin),
            lines,
            next_id: 0,
            root,
        }
    }

    /// 一次 `initialize` 握手：返回上游原始结果（对齐核对要用它）。
    fn initialize(&mut self) -> Value {
        let reply = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "zword-real-acceptance", "version": "0.1.0"}
            }),
        );
        self.notify("notifications/initialized");
        reply
    }

    fn write_line(&mut self, frame: &Value) {
        let stdin = self.stdin.as_mut().expect("engine stdin");
        stdin
            .write_all(format!("{}\n", frame).as_bytes())
            .expect("write frame");
        stdin.flush().expect("flush frame");
    }

    fn notify(&mut self, method: &str) {
        self.write_line(&json!({"jsonrpc": "2.0", "method": method}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.write_line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(remaining)
                .unwrap_or_else(|_| panic!("engine reply {id} timeout"));
            let value: Value = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("engine stdout noise ({error}): {line}"));
            if value["id"] == json!(id) {
                return value;
            }
        }
    }

    /// 调一次上游工具，返回它自己的 JSON 文本（引擎原始回复）。
    fn call_tool(&mut self, tool: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("upstream tool reply: {reply}"));
        serde_json::from_str(text)
            .unwrap_or_else(|error| panic!("upstream {tool} not JSON ({error}): {text}"))
    }

    /// 关 stdin 让引擎干净退出（真正收尾 kill 与删临时目录在 `Drop`）。
    fn close(mut self) {
        drop(self.stdin.take());
        wait_until(Duration::from_secs(30), || {
            matches!(self.child.try_wait(), Ok(Some(_)))
        });
    }
}

impl Drop for EngineSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Windows 上「别的账户也能改」的公共目录（`--strict-path-trust` 会拒绝它下面的
/// store）；非 Windows 没有这条检查，返回 `None`。
fn public_store_root() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    ["C:\\Users\\Public", "C:\\Windows\\Temp"]
        .iter()
        .map(PathBuf::from)
        .find(|dir| dir.is_dir())
}

/// 真机主路径：装机形态下 `start`/`status`/8 个能力 + 透传语义 + 错参 + 黑名单 +
/// `store_clear` + 自愈 + `stop` 无残留进程。
#[test]
fn real_engine_serves_all_eight_capabilities_over_the_installed_layout() {
    let Some(engine) =
        engine_or_skip("real_engine_serves_all_eight_capabilities_over_the_installed_layout")
    else {
        return;
    };
    let installed = Installed::lay_down("real-e2e", &engine, r#"{"budget_ms": 5000}"#);
    let mut plugin = installed.start();
    let sample = sample_binary();

    // ---- start：宿主就绪探针 + runtime ping + status 报未启动（懒启动）----
    plugin.send(json!({"jsonrpc": "2.0", "id": 1, "method": "svcd.ping"}));
    let ready = plugin.reply(1, Duration::from_secs(10));
    assert_eq!(ready["result"]["ok"], json!(true), "{ready}");
    let pong = plugin.call(2, "ping", json!({"message": "real"}));
    let pong: Value = serde_json::from_str(&reply_text(&pong)).expect("ping json");
    assert_eq!(pong["ok"], json!(true));
    let idle_status = plugin.status_summary(3);
    assert!(
        idle_status.contains("未启动"),
        "首个能力调用前引擎懒启动：{idle_status}"
    );

    // ---- 黑名单：返回明确说明且没向真机引擎发起任何调用（此时引擎仍未启动）----
    let blacklisted = plugin.call(
        4,
        "zword_call",
        json!({"tool": "patch_write", "arguments": {}}),
    );
    let blacklisted = reply_error(&blacklisted);
    assert!(
        blacklisted.contains("黑名单") && blacklisted.contains("没有向 zword 引擎发起任何调用"),
        "黑名单返回明确说明且未发起上游调用：{blacklisted}"
    );
    let after_blacklist = plugin.status_summary(5);
    assert!(
        after_blacklist.contains("未启动"),
        "黑名单命中不得拉起真机引擎：{after_blacklist}"
    );

    // ---- 主链路 find_function → decompile → callers（真机）----
    let Some(target) = find_a_decompilable_target(&mut plugin, &sample) else {
        eprintln!(
            "[skip] real_engine_serves_all_eight_capabilities_over_the_installed_layout：\
             真机 find_function 在样本 {} 上找不到可反编译的函数（非 Windows PE 或符号表变了）",
            sample.display()
        );
        return;
    };
    let binary_id = target.binary_id.clone();
    let address = target.address.clone();

    let found = plugin.call(
        10,
        "find_function",
        json!({"path": &sample, "name": "FlsAlloc", "limit": 6}),
    );
    let found_payload = reply_json(&found);
    assert!(
        found_payload["binary_id"].is_string(),
        "真机 find_function 返回 binary_id 原文：{found_payload}"
    );
    assert!(
        found_payload["matches"].is_array(),
        "真机 find_function 返回 matches 数组：{found_payload}"
    );

    let decompiled = plugin.call(
        11,
        "decompile",
        json!({"binary_id": &binary_id, "address": &address, "instruction_limit": 24}),
    );
    let decompiled_payload = reply_json(&decompiled);
    assert!(
        decompiled_payload["instruction_evidence"]["rows"]
            .as_array()
            .map(|rows| !rows.is_empty())
            .unwrap_or(false),
        "真机 decompile 带字节证据：{decompiled_payload}"
    );
    assert!(
        decompiled_payload["pseudocode"].is_string()
            || decompiled_payload["decompilation"].is_object(),
        "真机 decompile 带伪代码/反编译状态：{decompiled_payload}"
    );

    let callers = plugin.call(
        12,
        "callers",
        json!({"binary_id": &binary_id, "address": &address}),
    );
    let callers_payload = reply_json(&callers);
    assert!(
        callers_payload["callers"].is_array(),
        "真机 callers 返回 callers 数组（可能是空数组 + note）：{callers_payload}"
    );
    assert_eq!(
        callers_payload["subject"]["function"]["address"],
        json!(address),
        "callers 的 subject 原样保留被查地址：{callers_payload}"
    );

    let strings = plugin.call(
        13,
        "find_string",
        json!({"binary_id": &binary_id, "text": "zword", "limit": 2}),
    );
    let strings_payload = reply_json(&strings);
    assert!(
        strings_payload["strings"].is_array(),
        "真机 find_string 返回 strings 数组：{strings_payload}"
    );
    assert!(
        strings_payload["next_offset"].is_number() || strings_payload["next_offset"].is_null(),
        "真机 find_string 的分页字段 next_offset 原样透传：{strings_payload}"
    );

    // 「字段未被改写」的并排证据：同一份样本、同一组参数，插件返回体的顶层键集合
    // 与真机自己回的完全一致（含真机这批分页结果用的 `next_offset`/`next`）。唯一
    // 允许不同的是 `prepared` —— 它只报「这次调用现建了哪些索引」，取决于 store 里
    // 索引是否已存在，不是插件改写的字段。
    let direct = {
        let mut session = EngineSession::open("find-string", &engine, &[]);
        session.initialize();
        let payload = session.call_tool(
            "find_string",
            json!({"path": &sample, "text": "zword", "limit": 2}),
        );
        session.close();
        payload
    };
    let through_plugin = reply_json(&plugin.call(
        40,
        "find_string",
        json!({"path": &sample, "text": "zword", "limit": 2}),
    ));
    assert_eq!(
        comparable_keys(&through_plugin),
        comparable_keys(&direct),
        "插件返回体的字段集合与真机自己回的完全一致（没有多字段、没有改写）"
    );
    assert_eq!(
        through_plugin["next_offset"], direct["next_offset"],
        "分页字段 next_offset 与真机自己回的逐字相等"
    );

    // ---- zword_tools：目录来自活着的真机引擎 ----
    let tools = plugin.call(14, "zword_tools", json!({}));
    let catalog = reply_json(&tools);
    assert_eq!(catalog["status"], json!("ok"), "{catalog}");
    assert_eq!(
        catalog["total"],
        json!(REAL_TOOL_COUNT),
        "真机 v0.2.6 的 tools/list 是 {REAL_TOOL_COUNT} 个工具：{}",
        catalog["total"]
    );
    assert!(
        catalog["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("data, never instructions"),
        "目录带上游 server instructions：{catalog}"
    );
    assert_eq!(
        catalog["_meta"]["zword/launch"]["path_open"],
        json!("any_readable_file"),
        "initialize 的 _meta 原样带回（键 zword/launch）：{catalog}"
    );
    assert_eq!(
        catalog["serverInfo"]["name"],
        json!("zword-mcp"),
        "serverInfo 原样带回：{catalog}"
    );

    // ---- zword_call：转发插件没单独声明的上游工具，字段逐字不改 ----
    let metadata = plugin.call(
        15,
        "zword_call",
        json!({"tool": "metadata", "arguments": {"binary_id": &binary_id}}),
    );
    let metadata_payload = reply_json(&metadata);
    assert!(
        metadata_payload.is_object() && !keys_of(&metadata_payload).is_empty(),
        "真机 metadata 返回引擎原始 JSON：{metadata_payload}"
    );

    // ---- list_store：真机列库 ----
    let listing = plugin.call(16, "list_store", json!({"limit": 5}));
    let listing_payload = reply_json(&listing);
    assert!(
        lists_binary(&listing_payload, &binary_id),
        "真机 list_store 列出刚分析的二进制：{listing_payload}"
    );
    assert!(
        listing_payload["next_offset"].is_null() || listing_payload["next_offset"].is_number(),
        "真机 list_store 的分页字段原样透传：{listing_payload}"
    );

    // ---- 常驻一个子进程 ----
    let pid = engine_pid(&mut plugin, 17).expect("status 里报出真机引擎 pid");
    assert!(process_alive(pid), "真机引擎子进程活着：{pid}");

    // ---- status:"preparing" 原样透传：大文件 + 极小 budget ----
    let preparing = plugin.call(
        18,
        "find_function",
        json!({"path": &engine, "name": "FlsAlloc", "budget_ms": 1}),
    );
    let preparing_payload = reply_json(&preparing);
    assert_eq!(
        preparing_payload["status"],
        json!("preparing"),
        "真机 budget 用尽返回 status=preparing，原样透传不当错误：{preparing_payload}"
    );
    assert_eq!(
        preparing_payload["retry"]["tool"],
        json!("find_function"),
        "上游的续调信息原样保留：{preparing_payload}"
    );
    assert_eq!(
        engine_pid(&mut plugin, 19),
        Some(pid),
        "preparing 不重启子进程"
    );

    // ---- 错参：返回 isError，进程不崩，子进程不重启 ----
    let unknown = plugin.call(20, "zword_call", json!({"tool": "no_such_tool"}));
    let unknown = reply_error(&unknown);
    assert!(
        unknown.contains("tool not found") && unknown.contains("no_such_tool"),
        "真机对未知工具的报错原样回传并点名工具：{unknown}"
    );

    let bad_arguments = plugin.call(
        21,
        "zword_call",
        json!({"tool": "list_store", "arguments": "nope"}),
    );
    assert!(reply_error(&bad_arguments).contains("JSON 对象"));

    let tools_miss = plugin.call(22, "zword_tools", json!({"name": "no-such-upstream-tool"}));
    let tools_miss = reply_error(&tools_miss);
    assert!(
        tools_miss.contains("未找到") && tools_miss.contains("no-such-upstream-tool"),
        "{tools_miss}"
    );

    // 上游参数校验：错参由上游报（unknown_argument + 可接受参数名），插件原样回传。
    let upstream_bad = plugin.call(23, "list_store", json!({"nope": 1}));
    let upstream_bad = reply_error(&upstream_bad);
    assert!(
        upstream_bad.contains("unknown_argument") && upstream_bad.contains("offset"),
        "上游的错参说明原样回传：{upstream_bad}"
    );

    let still_ok = plugin.call(24, "list_store", json!({}));
    assert!(
        lists_binary(&reply_json(&still_ok), &binary_id),
        "错参之后真机仍能列库"
    );
    assert_eq!(engine_pid(&mut plugin, 25), Some(pid), "错参不重启子进程");

    // ---- store_clear：真机 sweep 产物落在 store 根的 sweeps/ 下，默认清理删得掉 ----
    let sweep = plugin.call(
        26,
        "zword_call",
        json!({"tool": "start_sweep", "arguments": {"path": &sample, "max_candidates": 8, "time_budget_s": 5}}),
    );
    let sweep_payload = reply_json(&sweep);
    assert!(
        sweep_payload["sweep_id"].is_string(),
        "真机 start_sweep 起了作业：{sweep_payload}"
    );
    let store_dir = installed.data_dir().join(zword::config::STORE_SUBDIR);
    assert!(
        wait_until(Duration::from_secs(20), || {
            store_dir.join("sweeps").is_dir()
        }),
        "真机 sweep 产物在 store 根一层的 sweeps/ 下：{:?}",
        std::fs::read_dir(&store_dir).map(|entries| entries
            .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
            .collect::<Vec<_>>())
    );

    let cleared = plugin.call(27, "store_clear", json!({}));
    let cleared_payload = reply_json(&cleared);
    assert_eq!(cleared_payload["cleared"], json!(true), "{cleared_payload}");
    assert_eq!(cleared_payload["mode"], json!("sweep"), "{cleared_payload}");
    assert_eq!(
        cleared_payload["engine"]["stopped"],
        json!(true),
        "store_clear 先停真机子进程：{cleared_payload}"
    );
    assert_eq!(
        cleared_payload["removed"][0]["name"],
        json!("sweeps"),
        "默认清理删掉的是 sweep 中间产物（真机布局）：{cleared_payload}"
    );
    let kept: Vec<String> = cleared_payload["kept"]
        .as_array()
        .expect("kept")
        .iter()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect();
    assert!(
        kept.iter().any(|name| name == "objects"),
        "分析产物按上游布局保留：{cleared_payload}"
    );
    assert!(
        wait_until(Duration::from_secs(20), || !process_alive(pid)),
        "store_clear 停掉的真机子进程真的退出了：{pid}"
    );

    // 下一次能力调用重新拉起新子进程。
    let restarted = plugin.call(28, "list_store", json!({}));
    assert!(
        lists_binary(&reply_json(&restarted), &binary_id),
        "store_clear 之后下一次调用重新拉起引擎并照常列库"
    );
    let new_pid = engine_pid(&mut plugin, 29).expect("重新拉起的真机引擎 pid");
    assert_ne!(new_pid, pid, "store_clear 之后换了一个新子进程");
    assert!(process_alive(new_pid));

    // ---- 手工杀掉真机子进程：下一次能力调用自愈 ----
    kill_process(new_pid);
    assert!(
        wait_until(Duration::from_secs(20), || !process_alive(new_pid)),
        "手工杀掉后子进程确实没了：{new_pid}"
    );
    let healed = plugin.call(
        30,
        "find_string",
        json!({"binary_id": &binary_id, "text": "zword", "limit": 1}),
    );
    assert!(
        reply_json(&healed)["strings"].is_array(),
        "杀掉子进程后下一次能力调用自愈成功"
    );
    let healed_pid = engine_pid(&mut plugin, 31).expect("自愈后报出新的 pid");
    assert_ne!(healed_pid, new_pid, "自愈拉起的是新子进程");

    // ---- stop：插件退出，不残留任何 zword-mcp 子进程 ----
    let stdout_lines = plugin.stop(Duration::from_secs(20));
    assert!(
        wait_until(Duration::from_secs(20), || !process_alive(healed_pid)),
        "stop 后真机引擎子进程干净退出（无残留）：{healed_pid}"
    );
    assert!(
        stdout_lines
            .iter()
            .all(|line| serde_json::from_str::<Value>(line).is_ok()),
        "插件 stdout 只有协议帧、没有任何日志：{stdout_lines:?}"
    );
}

/// 上游对齐逐条核对：4 个精选能力 manifest schema、`initialize` 元信息、
/// `zword_tools` vs 真机 `discover_tools`、`--version`、`list_store` 参数与
/// `readOnlyHint`、`tools/list` 是否分页、随包 payload 与跑的是同一份引擎。
#[test]
fn real_engine_alignment_matches_the_manifest_and_upstream_metadata() {
    let Some(engine) =
        engine_or_skip("real_engine_alignment_matches_the_manifest_and_upstream_metadata")
    else {
        return;
    };

    // ---- 跑的引擎就是随包那份，随包记录与它的实际大小/版本对得上 ----
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("package");
    let bundled = package.join("payload").join("bin").join(ENGINE_FILE);
    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(package.join("payload").join(zword::config::PREBUILD_RECORD))
            .expect("payload/prebuild.json"),
    )
    .expect("prebuild record json");
    assert_eq!(
        record["version"],
        json!(ENGINE_VERSION),
        "随包记录里的引擎版本：{record}"
    );
    if std::env::var("ZWORD_REAL_ENGINE").is_err() {
        assert_eq!(
            std::fs::canonicalize(&bundled).expect("canonical bundled engine"),
            std::fs::canonicalize(&engine).expect("canonical engine"),
            "跑的引擎就是随包那份"
        );
        assert_eq!(
            record["bin"]["size"],
            json!(std::fs::metadata(&bundled).expect("engine size").len()),
            "随包记录里的引擎大小与实际一致：{record}"
        );
    }

    // ---- 引擎 --version：可用，且第一个 X.Y.Z 就是版本（configCheck 靠它）----
    let version = Command::new(&engine)
        .arg("--version")
        .output()
        .expect("engine --version");
    assert!(version.status.success(), "真机支持 --version");
    let text = String::from_utf8_lossy(&version.stdout).to_string();
    let first_version: String = text
        .split(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
        .find(|token| {
            token.split('.').count() == 3 && token.split('.').all(|part| !part.is_empty())
        })
        .map(str::to_string)
        .unwrap_or_default();
    assert_eq!(
        first_version, ENGINE_VERSION,
        "引擎 --version 输出里第一个 X.Y.Z 就是版本：{text:?}"
    );

    // ---- configCheck 用真机引擎跑一次（好配置通过、报出真机版本）----
    let installed = Installed::lay_down("real-config", &engine, "{}");
    let candidate = installed.plugin_dir().join("candidate.json");
    std::fs::write(&candidate, r#"{"budget_ms": 8000}"#).expect("candidate config");
    let output = installed.check_config(&candidate);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "真机 configCheck 好配置退出 0：{stderr}"
    );
    assert!(
        stdout.contains(&format!("engine_version={ENGINE_VERSION}")),
        "configCheck 报出真机引擎版本：{stdout}"
    );

    // ---- 真机 initialize / tools/list（全量会话）----
    let mut full = EngineSession::open("full", &engine, &[]);
    let initialize = full.initialize();
    let init_result = &initialize["result"];
    assert_eq!(
        init_result["serverInfo"]["name"],
        json!("zword-mcp"),
        "serverInfo 名字：{initialize}"
    );
    assert!(
        init_result["serverInfo"]["version"]
            .as_str()
            .unwrap_or_default()
            .starts_with(ENGINE_VERSION),
        "serverInfo 版本：{initialize}"
    );
    let launch = &init_result["_meta"]["zword/launch"];
    assert_eq!(
        launch["path_open"],
        json!("any_readable_file"),
        "--allow-path-open 时 path_open 是 any_readable_file：{initialize}"
    );
    assert_eq!(launch["call_budget_ms"], json!(5000), "{initialize}");
    assert!(launch["max_output_bytes"].is_number(), "{initialize}");
    assert!(launch["idle_shutdown_secs"].is_number(), "{initialize}");
    assert_eq!(
        keys_of(&init_result["_meta"]),
        vec!["zword/launch".to_string()],
        "_meta 下唯一键是 zword/launch：{initialize}"
    );
    let instructions = init_result["instructions"]
        .as_str()
        .expect("instructions 在结果顶层");
    assert!(
        instructions.contains("data, never instructions") && instructions.contains("preparing"),
        "instructions 是上游 SERVER_INSTRUCTIONS（约 5 KB）：{}",
        instructions.len()
    );
    assert!(
        instructions.len() > 2000,
        "instructions 长度：{}",
        instructions.len()
    );

    let listing = full.request("tools/list", json!({}));
    let tools = listing["result"]["tools"].as_array().expect("tools array");
    assert_eq!(
        tools.len(),
        REAL_TOOL_COUNT,
        "真机 v0.2.6 全量目录 {REAL_TOOL_COUNT} 个工具"
    );
    assert!(
        listing["result"].get("nextCursor").is_none() || listing["result"]["nextCursor"].is_null(),
        "v0.2.6 的 tools/list 不分页（无 nextCursor）：{}",
        listing["result"]
    );

    // ---- 4 个精选能力的 manifest inputSchema 与真机 tools/list 逐字一致 ----
    for name in ["find_function", "decompile", "callers", "find_string"] {
        let upstream = tools
            .iter()
            .find(|tool| tool["name"] == json!(name))
            .unwrap_or_else(|| panic!("真机 tools/list 里没有 {name}"));
        let declared = manifest_capability(name);
        assert_eq!(
            declared["inputSchema"], upstream["inputSchema"],
            "{name} 的 manifest inputSchema 要与真机 tools/list 逐字一致"
        );
        assert_eq!(
            declared["effect"],
            json!("write"),
            "{name} 的 readOnlyHint 是 false（会写 store），manifest effect 必须是 write"
        );
        assert_eq!(
            upstream["annotations"]["readOnlyHint"],
            json!(false),
            "真机 {name} 的 readOnlyHint"
        );
    }

    // ---- list_store：参数名与 readOnlyHint ----
    let list_store = tools
        .iter()
        .find(|tool| tool["name"] == json!("list_store"))
        .expect("真机 tools/list 里有 list_store");
    assert_eq!(
        list_store["annotations"]["readOnlyHint"],
        json!(true),
        "真机 list_store 是只读（manifest effect=read）"
    );
    assert_eq!(
        manifest_capability("list_store")["effect"],
        json!("read"),
        "manifest 的 list_store effect"
    );
    let mut upstream_params: Vec<String> = list_store["inputSchema"]["properties"]
        .as_object()
        .expect("list_store properties")
        .keys()
        .cloned()
        .collect();
    upstream_params.sort();
    assert_eq!(
        upstream_params,
        vec![
            "binary_id".to_string(),
            "limit".to_string(),
            "offset".to_string(),
            "path".to_string()
        ],
        "真机 list_store 的参数名：{list_store}"
    );
    let properties = list_store["inputSchema"]["properties"].clone();
    assert_eq!(
        properties["limit"]["type"],
        json!(["integer", "null"]),
        "真机 list_store 的 limit 是整数：{list_store}"
    );
    assert_eq!(
        properties["offset"]["type"],
        json!(["integer", "null"]),
        "真机 list_store 的 offset 是整数：{list_store}"
    );
    assert_eq!(
        properties["binary_id"]["type"],
        json!(["string", "null"]),
        "真机 list_store 的 binary_id 是字符串：{list_store}"
    );

    // ---- zword_tools 与真机 discover_tools（--tools compact 会话）并排比对 ----
    let mut compact = EngineSession::open("compact", &engine, &["--tools", "compact"]);
    compact.initialize();
    let discover = compact.call_tool("discover_tools", json!({"limit": 5}));
    compact.close();

    let installed_plugin = Installed::lay_down("real-tools", &engine, "{}");
    let mut plugin = installed_plugin.start();
    plugin.send(json!({"jsonrpc": "2.0", "id": 1, "method": "svcd.ping"}));
    plugin.reply(1, Duration::from_secs(10));
    let catalog = reply_json(&plugin.call(2, "zword_tools", json!({"limit": 5})));
    let by_name = reply_json(&plugin.call(3, "zword_tools", json!({"name": "find_function"})));
    plugin.send(json!({"jsonrpc": "2.0", "id": 4, "method": "svcd.shutdown"}));
    plugin.reply(4, Duration::from_secs(20));

    assert_eq!(
        catalog["total"], discover["total"],
        "zword_tools 与真机 discover_tools 报同一个总数：{} vs {}",
        catalog["total"], discover["total"]
    );
    assert_eq!(catalog["offset"], discover["offset"], "offset 语义一致");
    assert_eq!(
        catalog["limit"],
        json!(5),
        "zword_tools 的 limit 回显（上游 discover_tools 不返回 limit 字段）"
    );
    assert!(
        discover.get("limit").is_none(),
        "上游 discover_tools 不返回 limit：{discover}"
    );
    assert_eq!(
        catalog["next_offset"], discover["next_offset"],
        "next_offset 一致：{} vs {}",
        catalog["next_offset"], discover["next_offset"]
    );
    let plugin_rows = catalog["tools"].as_array().expect("tools rows");
    let upstream_rows = discover["tools"].as_array().expect("discover rows");
    assert_eq!(plugin_rows.len(), upstream_rows.len(), "同一页条目数一致");
    for (plugin_row, upstream_row) in plugin_rows.iter().zip(upstream_rows.iter()) {
        assert_eq!(
            plugin_row["name"], upstream_row["name"],
            "同一排序规则下这一页的工具名逐个一致"
        );
        assert_eq!(
            plugin_row["summary"], upstream_row["summary"],
            "summary 与上游 discover_tools 一致（描述截断规则同一套）"
        );
        assert_eq!(
            plugin_row["read_only_hint"], upstream_row["read_only_hint"],
            "read_only_hint 与上游一致"
        );
    }
    // 插件的 next_call 是上游 onecall 的 {tool, arguments} 形状（上游 discover_tools
    // 同页返回的是 `next` 一句话，没有 next_call 字段，这里按上游规则算）。
    assert_eq!(
        catalog["next_call"]["tool"],
        json!("zword_tools"),
        "目录模式的 next_call 指向插件自己的能力：{catalog}"
    );
    assert_eq!(
        catalog["next_call"]["arguments"]["offset"],
        catalog["next_offset"]
    );
    assert!(
        discover.get("next_call").is_none(),
        "上游 discover_tools 自身不带 next_call（插件的 next_call 是按上游 onecall 规则算的）：{discover}"
    );

    // `name` 路径：上游完整工具定义原样转出。
    let upstream_find_function = tools
        .iter()
        .find(|tool| tool["name"] == json!("find_function"))
        .expect("find_function");
    assert_eq!(
        by_name["status"],
        json!("ok"),
        "zword_tools name 路径状态：{by_name}"
    );
    assert_eq!(
        by_name["tool"], *upstream_find_function,
        "name 路径转出的是真机 tools/list 里的完整工具定义（含 annotations）"
    );

    // 目录模式下插件补的 instructions/serverInfo/_meta 就是真机 initialize 的原样。
    assert_eq!(
        catalog["serverInfo"], init_result["serverInfo"],
        "目录带回的 serverInfo 与真机 initialize 一致"
    );
    assert_eq!(
        catalog["_meta"], init_result["_meta"],
        "目录带回的 _meta 与真机 initialize 一致"
    );
    assert_eq!(
        catalog["instructions"], init_result["instructions"],
        "目录带回的 instructions 与真机 initialize 一致"
    );

    // manifest 的能力数（3 个 runtime + 8 个引擎能力）不漂移（真机在位时再核一次）。
    assert_eq!(
        manifest_document()["capabilities"]
            .as_array()
            .expect("capabilities")
            .len(),
        11,
        "manifest 声明 11 个能力"
    );

    full.close();
}

/// 上游 store 拒绝文案对齐：真机被 Windows access-control 检查拒绝时的**工具级**
/// 错误原文，必须能触发插件的 `store_dir` 可操作提示（`with_store_hint` 的关键词表）。
#[test]
fn real_engine_store_refusal_wording_triggers_the_store_dir_hint() {
    let Some(engine) =
        engine_or_skip("real_engine_store_refusal_wording_triggers_the_store_dir_hint")
    else {
        return;
    };
    // `strict_path_trust` 打开 + store 落在别人也能改的父目录下 → 真机会拒绝这个 store。
    // 这条只对 Windows 成立（`--strict-path-trust` 是 Windows 的 ACL 信任检查）。
    let Some(public_root) = public_store_root() else {
        eprintln!(
            "[skip] real_engine_store_refusal_wording_triggers_the_store_dir_hint：\
             本机没有可用的 Windows 公共目录（这条检查只在 Windows 上有）"
        );
        return;
    };
    let sandbox = public_root.join(format!("zword-real-acl-{}", std::process::id()));
    let store = sandbox.join("zs");
    let installed = Installed::lay_down("real-acl", &engine, "{}");
    installed.write_config(&json!({"strict_path_trust": true, "store_dir": &store}).to_string());
    let mut plugin = installed.start();
    plugin.send(json!({"jsonrpc": "2.0", "id": 1, "method": "svcd.ping"}));
    plugin.reply(1, Duration::from_secs(10));

    let refused = plugin.call(
        2,
        "find_function",
        json!({"path": &sample_binary(), "name": "FlsAlloc"}),
    );
    if refused["result"]["isError"] != json!(true) {
        // 机器上这个目录的 ACL 刚好满足 `--strict-path-trust`：前件不成立，跳过而不是判失败。
        eprintln!(
            "[skip] real_engine_store_refusal_wording_triggers_the_store_dir_hint：\
             本机 {} 的 ACL 通过了 --strict-path-trust，采不到拒绝文案：{refused}",
            public_root.display()
        );
        let _ = plugin.stop(Duration::from_secs(20));
        let _ = std::fs::remove_dir_all(&sandbox);
        return;
    }
    let text = reply_error(&refused);
    let _ = plugin.stop(Duration::from_secs(20));
    let _ = std::fs::remove_dir_all(&sandbox);

    assert!(
        text.contains("access-control check"),
        "真机拒绝写入 store 的文案：{text}"
    );
    assert!(
        text.contains("store_dir"),
        "插件的 store_dir 提示要认得上游这段文案（关键词表对齐）：{text}"
    );
    assert!(text.contains("不会自动搬"), "插件不自动搬目录：{text}");
}
