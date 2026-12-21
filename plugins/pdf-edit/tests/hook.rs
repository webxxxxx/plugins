//! 一次性 hook 的入口：宿主按 `<exec> <能力名>` 起进程，arguments 是 stdin 上的一个 JSON 对象，
//! stdout 原文就是这次调用的文本结果（`ToolOutcome::Blob` 打成 `$blobPath` 对象）—— README §8.8。
//!
//! 这一格是 `modes: ["tool"]` 插件**唯一**被宿主调到的方式，而它只在宿主里露过馅：
//! `main` 以前只会进协议 1 的读循环，宿主那次 hook 调用拿到的是空 stdout（`isError: false` +
//! 空文本）—— `cargo test` 全绿看不出来。所以这里真起一次编好的进程（`CARGO_BIN_EXE_pdf-edit`），
//! 按宿主的姿势喂 stdin。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// 编好的插件二进制：`cargo test` 会为集成测试把它编出来。
fn plugin_binary() -> &'static str {
    env!("CARGO_BIN_EXE_pdf-edit")
}

fn tmpdir(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "pdf-edit-hook-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&base).expect("create tmpdir");
    base
}

/// 最小 PDF（1 页 1 行文字 "Hello"）：hook 要真的读一份文件才算答上了。
fn write_min_pdf(path: &Path) {
    use lopdf::{
        content::{Content, Operation},
        dictionary, Document, Object, Stream,
    };
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
            Operation::new("Tj", vec![Object::string_literal("Hello")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save min pdf");
}

/// 照宿主的姿势起一次 hook：`<exec> <能力名>`，arguments 写进 stdin 然后关掉。
/// hook 进程没有 `SVCD_CONFIG`（README §8.6），所以这里把外面的环境也摘干净。
/// 返回 (退出码是否 0, stdout, stderr)。
fn run_hook(
    capability: &str,
    arguments: &Value,
    plugin_dir: Option<&Path>,
) -> (bool, String, String) {
    let mut command = Command::new(plugin_binary());
    command
        .arg(capability)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("SVCD_CONFIG")
        .env_remove("SVCD_PLUGIN_DIR");
    if let Some(dir) = plugin_dir {
        command.env("SVCD_PLUGIN_DIR", dir);
    }
    let mut child = command.spawn().expect("起 hook 进程");
    child
        .stdin
        .as_mut()
        .expect("stdin 可写")
        .write_all(arguments.to_string().as_bytes())
        .expect("写 arguments");
    let out = child.wait_with_output().expect("等 hook 退出");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn hook_entry_answers_inspect_from_argv_and_stdin_arguments() {
    let dir = tmpdir("inspect");
    let pdf = dir.join("a.pdf");
    write_min_pdf(&pdf);

    let (ok, stdout, stderr) = run_hook("inspect", &json!({ "path": pdf.to_string_lossy() }), None);
    assert!(ok, "inspect 的 hook 应退出 0；stderr={stderr}");
    let doc: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|e| {
        panic!("stdout 应是 inspect 的 JSON（不是空、也不是协议帧）：{e}；stdout={stdout:?}")
    });
    assert_eq!(
        doc["page_count"], 1,
        "hook 应真的把这份 PDF 读出来了：{doc}"
    );
    assert_eq!(doc["pages"][0]["lines"][0]["text"], "Hello");
}

#[test]
fn hook_entry_reports_a_failure_as_a_non_zero_exit_with_the_reason_on_stderr() {
    // 缺必填参数：插件报错 → 退出码非 0（宿主按这次调用失败算），原因写 stderr。
    let (ok, stdout, stderr) = run_hook("inspect", &json!({}), None);
    assert!(
        !ok,
        "缺 path 的 inspect 应让 hook 退出非 0；stdout={stdout:?}"
    );
    assert!(
        stderr.contains("path"),
        "失败原因应写在 stderr（宿主把它当这次调用的原因）：{stderr}"
    );

    // argv 分派要校验能力名：未知能力名直接失败，而不是去等 stdin 上的协议帧。
    let (ok, stdout, stderr) = run_hook("nope", &json!({}), None);
    assert!(!ok, "未知能力名应失败；stdout={stdout:?}");
    assert!(
        stderr.contains("nope"),
        "stderr 应说明是哪个能力名不认识：{stderr}"
    );
}

/// hook 进程拿不到 `SVCD_CONFIG`，活动配置在 `<SVCD_PLUGIN_DIR>/config`（一个文件）——
/// 这是宿主的 hook 契约（README §8.6）。漏了这条，hook 里的 `read_root` / `write_root`
/// 会静默变回默认值（「配了 read_root 也不生效」），所以这里按宿主的姿势喂一次。
#[test]
fn hook_entry_reads_the_active_config_from_plugin_dir() {
    let dir = tmpdir("config");
    let read_root = dir.join("in");
    std::fs::create_dir_all(&read_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));
    // <plugin_dir>/config 是那个配置文件本身，不是目录。
    std::fs::write(
        dir.join("config"),
        json!({ "read_root": read_root.to_string_lossy() }).to_string(),
    )
    .unwrap();

    // 相对路径只有在 read_root 生效时才解析得出来：读不到配置就会报「找不到文件」。
    let (ok, stdout, stderr) = run_hook("inspect", &json!({ "path": "a.pdf" }), Some(&dir));
    assert!(
        ok,
        "read_root 生效时相对 path 应解析得出来；stderr={stderr}"
    );
    let doc: Value = serde_json::from_str(stdout.trim()).expect("inspect 的 JSON");
    assert_eq!(doc["page_count"], 1, "应读到 read_root 下那份 PDF：{doc}");
}
