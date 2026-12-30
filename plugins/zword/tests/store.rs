//! 能力层测试：`list_store` 只读列库（结果原样透传）与 `store_clear` 清理分析库
//! （默认只清 sweep 中间产物，`force` 才删整库，删前停子进程）。

mod common;

use std::path::PathBuf;

use serde_json::{json, Value};
use svcd_plugin::{Context, ParallelPlugin};
use zword::ZwordApp;

use common::{
    assert_capabilities_match_manifest, call_named, error_of, manifest_capability, text_of, TestEnv,
};

/// 按上游布局造一个分析库：sweep 中间产物（`sweeps/`、`sweep-<id>.json`）+ 分析产物
/// （`binaries/`、`index.json`）。默认清理只该动前一类。
fn seed_store(env: &TestEnv) {
    let store = &env.store;
    std::fs::create_dir_all(store.join("sweeps").join("job-1")).expect("sweeps/job-1");
    std::fs::write(
        store.join("sweeps").join("job-1").join("state.json"),
        vec![b'x'; 2048],
    )
    .expect("sweep state");
    std::fs::write(store.join("sweep-aa11.json"), vec![b'y'; 512]).expect("sweep file");
    std::fs::create_dir_all(store.join("binaries").join("aa11")).expect("binaries/aa11");
    std::fs::write(
        store.join("binaries").join("aa11").join("meta.json"),
        b"{\"binary_id\":\"aa11\"}",
    )
    .expect("binary meta");
    std::fs::write(store.join("index.json"), b"{}").expect("index");
}

/// 让 `sweeps/` 删不掉：Windows 用不共享 delete 的句柄占用里面的文件，Unix 把目录
/// 改成只读（删不掉里面的项）。Drop 时解除占用。
#[cfg(windows)]
struct ArtifactLock(#[allow(dead_code)] std::fs::File);

#[cfg(windows)]
fn lock_sweep_artifact(env: &TestEnv) -> ArtifactLock {
    use std::os::windows::fs::OpenOptionsExt;
    let path = env.store.join("sweeps").join("job-1").join("state.json");
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("占用 sweep 产物");
    ArtifactLock(file)
}

#[cfg(not(windows))]
struct ArtifactLock(PathBuf);

#[cfg(not(windows))]
fn lock_sweep_artifact(env: &TestEnv) -> ArtifactLock {
    use std::os::unix::fs::PermissionsExt;
    let dir = env.store.join("sweeps");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod sweeps");
    ArtifactLock(dir)
}

#[cfg(not(windows))]
impl Drop for ArtifactLock {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn manifest_list_store_schema_declares_every_upstream_parameter() {
    let list_store = manifest_capability("list_store");
    let properties = list_store["inputSchema"]["properties"]
        .as_object()
        .expect("list_store properties");
    let mut declared: Vec<&str> = properties.keys().map(String::as_str).collect();
    declared.sort();
    // 上游 v0.2.6 `tools/list` 里 list_store 接受的就是这四个（参数原样转发，
    // manifest 少声明一个 agent 就发现不了它）。
    assert_eq!(
        declared,
        vec!["binary_id", "limit", "offset", "path"],
        "manifest 的 list_store 参数要与上游一致：{list_store}"
    );
    assert!(
        list_store["inputSchema"]
            .get("additionalProperties")
            .is_none(),
        "不额外收紧 list_store 的参数契约：{list_store}"
    );
}

#[test]
fn manifest_declares_list_store_read_and_store_clear_write() {
    assert_capabilities_match_manifest();

    let list_store = manifest_capability("list_store");
    assert_eq!(list_store["effect"], json!("read"), "list_store 是只读能力");
    assert_eq!(list_store["inputSchema"]["type"], json!("object"));
    assert!(
        list_store["inputSchema"]
            .get("additionalProperties")
            .is_none(),
        "list_store 的参数契约由上游负责，不额外收紧：{list_store}"
    );

    let store_clear = manifest_capability("store_clear");
    assert_eq!(
        store_clear["effect"],
        json!("write"),
        "store_clear 会删文件，必须是 write"
    );
    assert_eq!(store_clear["inputSchema"]["type"], json!("object"));
    assert_eq!(
        store_clear["inputSchema"]["properties"]["force"]["type"],
        json!("boolean")
    );
    assert_eq!(
        store_clear["inputSchema"]["additionalProperties"],
        json!(false),
        "只接受 force，不允许用参数指定别的路径：{store_clear}"
    );
    assert!(
        store_clear["inputSchema"]["properties"]
            .get("path")
            .is_none(),
        "不允许用参数指定删除目标：{store_clear}"
    );
}

#[test]
fn list_store_returns_the_upstream_result_untouched() {
    let env = TestEnv::new("list-store", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let raw = text_of(call_named(&app, "list_store", json!({})));
    let payload: Value = serde_json::from_str(&raw).expect("上游 JSON 文本");
    // 逐字段比对：插件不得改写字段、不得增删包装层。
    assert_eq!(payload["status"], json!("ok"));
    assert_eq!(payload["store"], json!("stub-store"));
    assert_eq!(payload["total"], json!(2));
    assert_eq!(payload["next_offset"], json!(2), "分页字段原样保留");
    assert_eq!(
        payload["rows"],
        json!([
            {"binary_id": "aa11", "name": "sample.exe", "bytes": 1024},
            {"binary_id": "bb22", "name": "lib.dll", "bytes": 2048}
        ])
    );
    assert_eq!(
        payload.as_object().expect("object").len(),
        6,
        "字段集合未被插件改写：{raw}"
    );

    // 确实转发的就是上游同名工具 `list_store`。
    let forwarded: Vec<String> = env
        .messages()
        .iter()
        .filter(|message| message["method"] == json!("tools/call"))
        .filter_map(|message| message["params"]["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(forwarded, vec!["list_store".to_string()]);
}

#[test]
fn list_store_forwards_pagination_arguments_upstream_unchanged() {
    let env = TestEnv::new("list-store-args", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let raw = text_of(call_named(
        &app,
        "list_store",
        json!({"offset": 20, "limit": 5}),
    ));
    let payload: Value = serde_json::from_str(&raw).expect("上游 JSON 文本");
    assert_eq!(
        payload["received_arguments"],
        json!({"offset": 20, "limit": 5}),
        "分页参数原样透传，插件不解释、不裁剪：{raw}"
    );
}

#[test]
fn list_store_rejects_arguments_that_are_not_a_json_object() {
    let env = TestEnv::new("list-store-error", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let error = error_of(call_named(&app, "list_store", json!("not-an-object")));
    assert!(
        error.contains("JSON 对象"),
        "参数不是对象要给出明确错误：{error}"
    );
    assert!(
        !env.log_path().exists(),
        "参数错误不得启动引擎或发起 tools/call"
    );
}

#[test]
fn store_clear_by_default_removes_only_sweep_artifacts_and_keeps_analysis_products() {
    let env = TestEnv::new("clear-sweep", 120_000);
    seed_store(&env);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let raw = text_of(call_named(&app, "store_clear", json!({})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert_eq!(payload["mode"], json!("sweep"), "{raw}");
    assert_eq!(
        payload["store"],
        json!(env.store.display().to_string()),
        "报告的就是配置解析出的那个 store 目录：{raw}"
    );
    assert_eq!(payload["store_existed"], json!(true), "{raw}");
    assert_eq!(
        payload["store_removed"],
        json!(false),
        "默认不删整库：{raw}"
    );

    // sweep 中间产物清掉了。
    assert!(!env.store.join("sweeps").exists(), "sweeps/ 应被清掉");
    assert!(
        !env.store.join("sweep-aa11.json").exists(),
        "sweep-*.json 应被清掉"
    );
    // 分析产物仍在。
    assert!(
        env.store
            .join("binaries")
            .join("aa11")
            .join("meta.json")
            .exists(),
        "binaries/ 下的分析产物必须保留"
    );
    assert!(env.store.join("index.json").exists(), "index.json 必须保留");
    assert!(
        env.store.exists(),
        "默认不清 sweep 之外的东西，store 目录本身还在"
    );

    let removed: Vec<&str> = payload["removed"]
        .as_array()
        .expect("removed array")
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect();
    assert_eq!(removed, vec!["sweep-aa11.json", "sweeps"], "{raw}");
    assert_eq!(
        payload["freed_bytes"],
        json!(512 + 2048),
        "报告实际释放的字节数：{raw}"
    );
    let kept: Vec<&str> = payload["kept"]
        .as_array()
        .expect("kept array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(kept, vec!["binaries", "index.json"], "{raw}");
    assert!(
        payload["note"].as_str().expect("note").contains("force"),
        "提示怎样才删整库：{raw}"
    );
    assert!(
        env.start_pids().is_empty(),
        "清理 store 不需要拉起引擎子进程"
    );
}

#[test]
fn store_clear_ignores_allow_roots_and_only_touches_the_resolved_store() {
    let env = TestEnv::new("clear-allow-roots", 120_000);
    let allowed = env.root.join("allowed");
    std::fs::create_dir_all(&allowed).expect("allowed root");
    std::fs::write(allowed.join("sample.bin"), b"sample").expect("sample");
    seed_store(&env);
    let context = Context::from_env();
    let mut config = env.config.clone();
    config.allow_roots = vec![allowed.clone()];
    let app = ZwordApp::with_config(&context, config);

    let raw = text_of(call_named(&app, "store_clear", json!({})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert!(!env.store.join("sweeps").exists());
    assert!(
        allowed.join("sample.bin").exists(),
        "allow_roots 里的目录不是 store，不该被碰"
    );
}

#[test]
fn store_clear_stops_the_engine_first_and_the_next_call_restarts_it() {
    let env = TestEnv::new("clear-stop-engine", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    // 先把常驻子进程拉起来。
    let ok = text_of(call_named(&app, "zword_call", json!({"tool": "echo"})));
    assert!(ok.contains("echo"), "{ok}");
    let pids = env.start_pids();
    assert_eq!(pids.len(), 1, "{pids:?}");
    let first = pids[0];

    seed_store(&env);
    let raw = text_of(call_named(&app, "store_clear", json!({})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["engine"]["stopped"], json!(true), "{raw}");
    assert_eq!(payload["engine"]["pid"], json!(first), "{raw}");
    assert_eq!(
        payload["engine"]["forced_kill"],
        json!(false),
        "关 stdin 后干净退出，没有用到 kill：{raw}"
    );
    assert!(
        env.has_exit_event(first),
        "删之前桥接子进程已经停干净（stub 记下了 exit 事件）"
    );
    assert_eq!(
        env.start_pids().len(),
        1,
        "删完不自动重启子进程：下次能力调用才拉起"
    );

    // 下一次能力调用重新拉起子进程并成功。
    let ok = text_of(call_named(
        &app,
        "zword_call",
        json!({"tool": "echo", "arguments": {"after": "clear"}}),
    ));
    let payload: Value = serde_json::from_str(&ok).expect("echo json");
    assert_eq!(payload["arguments"], json!({"after": "clear"}));
    let pids = env.start_pids();
    assert_eq!(pids.len(), 2, "下次能力调用重新拉起一次：{pids:?}");
    assert_ne!(pids[0], pids[1], "确实换了新子进程");
}

#[test]
fn store_clear_force_removes_the_whole_store_and_the_next_call_recreates_it() {
    let env = TestEnv::new("clear-force", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let ok = text_of(call_named(&app, "zword_call", json!({"tool": "echo"})));
    assert!(ok.contains("echo"), "{ok}");
    let first = env.start_pids()[0];
    seed_store(&env);

    let raw = text_of(call_named(&app, "store_clear", json!({"force": true})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert_eq!(payload["mode"], json!("force"), "{raw}");
    assert_eq!(payload["store_removed"], json!(true), "{raw}");
    assert_eq!(payload["engine"]["stopped"], json!(true), "{raw}");
    assert_eq!(payload["kept"], json!([]), "{raw}");
    assert!(
        payload["freed_bytes"].as_u64().expect("freed_bytes") >= 512 + 2048,
        "整个库的占用都算进释放量：{raw}"
    );
    assert!(
        !env.store.exists(),
        "force:true 才删除整个 store 目录（含 binaries/ 与 index.json）"
    );
    assert!(env.has_exit_event(first), "删之前子进程已停干净");
    assert_eq!(env.start_pids().len(), 1, "删完不自动重启子进程");

    // 下一次能力调用重新拉起子进程并重新创建 store。
    let ok = text_of(call_named(&app, "zword_call", json!({"tool": "echo"})));
    assert!(ok.contains("echo"), "{ok}");
    assert!(env.store.exists(), "下次能力调用重新创建 store 目录");
    let pids = env.start_pids();
    assert_eq!(pids.len(), 2, "{pids:?}");
    assert_ne!(pids[0], pids[1]);
}

#[test]
fn store_clear_on_a_missing_store_is_not_an_error_and_creates_nothing() {
    let env = TestEnv::new("clear-missing", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let raw = text_of(call_named(&app, "store_clear", json!({})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert_eq!(payload["store_existed"], json!(false), "{raw}");
    assert_eq!(payload["removed"], json!([]), "{raw}");
    assert_eq!(payload["freed_bytes"], json!(0), "{raw}");
    assert!(
        payload["note"].as_str().expect("note").contains("不存在"),
        "说清没有可清的内容：{raw}"
    );
    assert!(!env.store.exists(), "清理不该顺手创建 store 目录");

    let raw = text_of(call_named(&app, "store_clear", json!({"force": true})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert_eq!(payload["store_existed"], json!(false), "{raw}");
    assert_eq!(payload["store_removed"], json!(false), "{raw}");
}

#[test]
fn store_clear_rejects_arguments_that_could_point_the_delete_elsewhere() {
    let env = TestEnv::new("clear-args", 120_000);
    let outside = env.root.join("outside");
    std::fs::create_dir_all(outside.join("precious")).expect("outside");
    std::fs::write(outside.join("precious").join("keep.txt"), b"keep").expect("keep");
    seed_store(&env);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let outside_text = outside.display().to_string();
    for arguments in [
        json!({"path": outside_text}),
        json!({"store_dir": outside_text}),
        json!({"target": "../.."}),
        json!({"force": true, "path": outside_text}),
    ] {
        let error = error_of(call_named(&app, "store_clear", arguments.clone()));
        assert!(error.contains("store_clear"), "{error}");
        assert!(
            error.contains("不接受参数"),
            "明确说明参数不被接受：{error}"
        );
        assert!(
            error.contains("不能用参数指定"),
            "说明为什么不能用参数指路：{error}"
        );
    }

    let not_bool = error_of(call_named(&app, "store_clear", json!({"force": "yes"})));
    assert!(
        not_bool.contains("force") && not_bool.contains("布尔"),
        "{not_bool}"
    );
    let not_object = error_of(call_named(&app, "store_clear", json!("nope")));
    assert!(not_object.contains("JSON 对象"), "{not_object}");

    // 参数错误时什么都没删，也没碰 store 之外的目录。
    assert!(
        env.store.join("sweeps").exists(),
        "参数错误不得删除任何东西"
    );
    assert!(env.store.join("sweep-aa11.json").exists());
    assert!(
        outside.join("precious").join("keep.txt").exists(),
        "store 之外的目录一个字都不能动"
    );
    assert!(env.start_pids().is_empty(), "参数错误不得启动引擎");
}

#[test]
fn store_clear_refuses_a_target_outside_the_configured_store() {
    let env = TestEnv::new("clear-guard", 120_000);
    seed_store(&env);
    std::fs::write(env.root.join("marker.txt"), b"marker").expect("marker");
    let context = Context::from_env();

    // store_dir 指到宿主临时目录的上级：不是分析库，拒绝执行（连 force 也拒绝）。
    let mut ancestor = env.config.clone();
    ancestor.store_dir = env.root.clone();
    let app = ZwordApp::with_config(&context, ancestor);
    let error = error_of(call_named(&app, "store_clear", json!({"force": true})));
    assert!(error.contains("未执行"), "{error}");
    assert!(error.contains("宿主临时目录"), "{error}");
    assert!(
        env.root.join("marker.txt").exists(),
        "拒绝执行时不得删除任何文件"
    );

    // 相对路径的 store_dir 同样拒绝。
    let mut relative = env.config.clone();
    relative.store_dir = PathBuf::from("zs");
    let app = ZwordApp::with_config(&context, relative);
    let error = error_of(call_named(&app, "store_clear", json!({"force": true})));
    assert!(error.contains("未执行"), "{error}");
    assert!(error.contains("绝对路径"), "{error}");
    assert!(env.root.join("marker.txt").exists());
}

#[test]
fn store_clear_reports_partial_deletion_instead_of_fake_success() {
    let env = TestEnv::new("clear-partial", 120_000);
    seed_store(&env);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let lock = lock_sweep_artifact(&env);
    let error = error_of(call_named(&app, "store_clear", json!({})));
    assert!(error.contains("未完成"), "{error}");
    assert!(error.contains("已删除"), "说清删了什么：{error}");
    assert!(error.contains("仍保留"), "说清剩下什么：{error}");
    assert!(error.contains("不报告成功"), "失败不得谎报成功：{error}");
    assert!(
        error.contains("sweep-aa11.json") && error.contains("sweeps"),
        "删掉的与删不掉的点名：{error}"
    );
    assert!(
        error.contains("被其它进程占用") || error.contains("不可写") || error.contains("被拒绝"),
        "给出失败原因：{error}"
    );
    assert!(
        !env.store.join("sweep-aa11.json").exists(),
        "能删的 sweep 产物确实删了"
    );
    assert!(
        env.store.join("sweeps").exists(),
        "删不掉的那项仍在（部分删除）"
    );
    assert!(
        env.store
            .join("binaries")
            .join("aa11")
            .join("meta.json")
            .exists(),
        "分析产物照旧保留"
    );

    // 解除占用后重试成功，磁盘回收干净。
    drop(lock);
    let raw = text_of(call_named(&app, "store_clear", json!({})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert!(!env.store.join("sweeps").exists());
    assert!(env.store.join("binaries").exists());
}

#[test]
fn store_clear_force_reports_failure_when_the_store_cannot_be_removed() {
    let env = TestEnv::new("clear-force-locked", 120_000);
    seed_store(&env);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let lock = lock_sweep_artifact(&env);
    let error = error_of(call_named(&app, "store_clear", json!({"force": true})));
    assert!(error.contains("未完成"), "{error}");
    assert!(error.contains("已删除"), "说清删了什么：{error}");
    assert!(error.contains("仍保留"), "说清剩下什么：{error}");
    assert!(error.contains("不报告成功"), "{error}");
    assert!(
        error.contains("sweeps") || error.contains("state.json"),
        "列出删不掉的项：{error}"
    );
    assert!(env.store.exists(), "整库没删掉，不得谎报成功");
    assert!(env.store.join("sweeps").exists());

    drop(lock);
    let raw = text_of(call_named(&app, "store_clear", json!({"force": true})));
    let payload: Value = serde_json::from_str(&raw).expect("store_clear 返回 JSON");
    assert_eq!(payload["cleared"], json!(true), "{raw}");
    assert!(!env.store.exists());
}

#[test]
fn store_clear_reports_a_clear_error_when_the_config_is_illegal() {
    let env = TestEnv::new("clear-bad-config", 120_000);
    seed_store(&env);
    let context = Context::from_env();
    // 运行期读到非法配置：引擎类与 store 能力都不能静默改用默认值（那会删错目录）。
    let app = ZwordApp::from_config_result(&context, Err("配置非法：未知键 foo".to_string()));
    let error = error_of(call_named(&app, "store_clear", json!({"force": true})));
    assert!(error.contains("配置非法"), "{error}");
    assert!(
        env.store.join("sweeps").exists(),
        "配置非法时不得删任何东西"
    );
    let error = error_of(call_named(&app, "list_store", json!({})));
    assert!(error.contains("配置非法"), "{error}");
}

#[test]
fn store_clear_capability_is_reachable_through_the_plugin_call_entry() {
    let env = TestEnv::new("clear-registered", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());
    // 不带取消的调用入口（宿主也可能走这条）与 call_cancellable 打同一个能力。
    let outcome = ParallelPlugin::call(&app, "store_clear", &json!({}));
    let payload: Value = serde_json::from_str(&text_of(outcome)).expect("store_clear JSON");
    assert_eq!(payload["mode"], json!("sweep"));
    assert_eq!(payload["store_existed"], json!(false));
}
