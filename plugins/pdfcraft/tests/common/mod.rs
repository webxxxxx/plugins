//! 集成测试共用的夹具：临时读写根 + 测试替身 CLI + 桥/插件构造。
//!
//! 只在 `tests/` 内用；不放被测逻辑。替身见 `tests/fixtures/fake_cli.rs`。
//! 每个测试二进制只用到其中一部分，所以整个模块允许 dead_code。
#![allow(dead_code)]

use pdfcraft::bridge::{Bridge, CliSearch, ToolReply};
use pdfcraft::config::Settings;
use pdfcraft::PdfCraft;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use webxui_app_runtime::{Context, Plugin, ToolOutcome};

/// 替身默认报出的工具（实测 217 个上游工具里与本插件相关的一小截：
/// 13 个薄封装 + 3 个经 `call` 可达的真工具）。
pub const ALL_TOOLS: &str = "command_list,command_run,command_batch,render_preview,doc_open,doc_inspect,doc_save,doc_close,text_extract,text_find,doc_combine,doc_split,doc_optimize,doc_export_text,doc_export_images,doc_list";

pub fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pdfcraft-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// `cargo test` 把 bin target 编在测试可执行文件旁边。
pub fn fake_cli() -> PathBuf {
    let exe = std::env::current_exe().expect("test exe path");
    let dir = exe.parent().and_then(Path::parent).expect("target dir");
    for name in ["pdfcraft-fake-cli.exe", "pdfcraft-fake-cli"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!(
        "找不到测试替身 pdfcraft-fake-cli（cargo test 应当已经编好它）：{}",
        dir.display()
    );
}

/// 包内真上游 CLI（只有跑过 scripts/prepare_payload.py 才有）。
pub fn bundled_real_cli() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "pdfcraft-cli.exe"
    } else {
        "pdfcraft-cli"
    };
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("bin")
        .join(name);
    candidate.is_file().then_some(candidate)
}

pub struct Fixture {
    pub root: PathBuf,
    pub read: PathBuf,
    pub write: PathBuf,
    pub spawn_log: PathBuf,
    pub call_log: PathBuf,
    /// 宿主 temp 目录（`$SVCD_TEMP_DIR`）：blob 写到它的 `incoming/` 下。
    pub temp: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Fixture {
    pub fn new(tag: &str) -> Fixture {
        let root = temp_dir(tag);
        let read = root.join("read");
        let write = root.join("write");
        let temp = root.join("temp");
        fs::create_dir_all(&read).unwrap();
        fs::create_dir_all(&write).unwrap();
        fs::create_dir_all(&temp).unwrap();
        let spawn_log = root.join("spawns.log");
        let call_log = root.join("calls.log");
        let env = vec![
            ("FAKE_CLI_TOOLS".to_string(), ALL_TOOLS.to_string()),
            (
                "FAKE_CLI_SPAWN_LOG".to_string(),
                spawn_log.display().to_string(),
            ),
            (
                "FAKE_CLI_CALL_LOG".to_string(),
                call_log.display().to_string(),
            ),
            (
                "FAKE_CLI_MARKER".to_string(),
                root.join("marker").display().to_string(),
            ),
        ];
        Fixture {
            root,
            read,
            write,
            spawn_log,
            call_log,
            temp,
            env,
        }
    }

    pub fn settings(&self) -> Settings {
        Settings {
            cli_path: fake_cli().display().to_string(),
            read_roots: vec![self.read.clone()],
            write_root: self.write.clone(),
            timeout_ms: 20_000,
            extra_args: Vec::new(),
            env: self.env.clone(),
        }
    }

    pub fn with_env(mut self, key: &str, value: &str) -> Fixture {
        self.env.retain(|(existing, _)| existing != key);
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    /// 用真上游 CLI 跑：把 `cli_path` 指向包内 CLI，清掉替身的环境变量。
    pub fn settings_for_real_cli(&self, cli: &Path) -> Settings {
        Settings {
            cli_path: cli.display().to_string(),
            read_roots: vec![self.read.clone()],
            write_root: self.write.clone(),
            timeout_ms: 30_000,
            extra_args: Vec::new(),
            env: Vec::new(),
        }
    }

    pub fn spawns(&self) -> Vec<String> {
        fs::read_to_string(&self.spawn_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    pub fn upstream_calls(&self) -> Vec<String> {
        fs::read_to_string(&self.call_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// 一个指向「哪都没有 CLI」的查找路径：不改进程 PATH，测试互不干扰。
    pub fn dead_cli_search(&self) -> CliSearch {
        let empty = self.root.join("no-cli-here");
        fs::create_dir_all(&empty).unwrap();
        CliSearch {
            exe_dir: empty.clone(),
            path_env: Some(empty.into_os_string()),
        }
    }

    /// 直接拿到桥（能力面之外，桥自己也是公开接缝）。
    pub fn bridge(&self) -> Bridge {
        self.bridge_with(self.settings())
    }

    pub fn bridge_with(&self, settings: Settings) -> Bridge {
        Bridge::new(Ok(settings), self.dead_cli_search())
    }

    pub fn plugin(&self) -> PdfCraft {
        self.plugin_with(self.settings())
    }

    pub fn plugin_with(&self, settings: Settings) -> PdfCraft {
        self.plugin_with_result(Ok(settings))
    }

    pub fn plugin_with_result(&self, settings: Result<Settings, String>) -> PdfCraft {
        let context = Context::from_env();
        // 显式给 temp：不然进程环境里的 SVCD_TEMP_DIR 会泄进测试，blob 写到外面去
        PdfCraft::with_settings_result(&context, settings, self.dead_cli_search())
            .with_temp_dir(Some(self.temp.clone()))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn text_of(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(text) => panic!("期望成功，拿到错误：{text}"),
        ToolOutcome::Blob { path, .. } => panic!("期望文本，却拿到 blob {}", path.display()),
    }
}

pub fn error_of(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Error(text) => text,
        ToolOutcome::Text(text) => panic!("期望错误，拿到成功：{text}"),
        ToolOutcome::Blob { path, .. } => panic!("期望错误，却拿到 blob {}", path.display()),
    }
}

pub fn blob_of(outcome: ToolOutcome) -> (PathBuf, String, String) {
    match outcome {
        ToolOutcome::Blob {
            path,
            name,
            mime_type,
        } => (path, name, mime_type),
        ToolOutcome::Text(text) => panic!("期望 blob，拿到文本：{text}"),
        ToolOutcome::Error(text) => panic!("期望 blob，拿到错误：{text}"),
    }
}

/// 解析能力返回的 JSON 文本。
pub fn json_of(outcome: ToolOutcome) -> Value {
    serde_json::from_str(&text_of(outcome)).expect("能力应当返回 JSON 文本")
}

/// 走 `call` 透传（测试里常用的一组快捷方式）。
pub fn call_of(app: &mut PdfCraft, tool: &str, arguments: Value) -> ToolOutcome {
    app.call("call", &json!({ "tool": tool, "arguments": arguments }))
}

pub fn bridge_call(bridge: &mut Bridge, tool: &str, arguments: Value) -> Result<ToolReply, String> {
    bridge
        .call_tool(tool, &arguments, None, &|| false)
        .map_err(|error| error.message())
}

/// 把上游 `content[0].text` 再解析一层（上游结果是 JSON 文本块）。
pub fn upstream_payload(value: &Value) -> Value {
    serde_json::from_str(value["content"][0]["text"].as_str().expect("上游文本块"))
        .expect("上游文本块里应当是 JSON")
}
