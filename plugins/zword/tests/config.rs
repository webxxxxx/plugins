//! 配置层测试：配置模板/schema、`UserConfig` 解析、`configCheck` 自检、运行期配置
//! 解析与引擎启动参数推导。
//!
//! 承重说明：`configCheck` 是纯解析 + 自检 —— 不启动引擎 MCP 会话、不写 store、
//! 不建目录、不碰网络。唯一会起的进程是内置引擎自己的 `--version` 版本探针
//! （读完即退、不带 `--store`、不握手），因为规格要求确认「包内引擎存在并能报出
//! 版本，且与随包 prebuild 记录一致」。

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use svcd_plugin::{Context, ParallelPlugin};
use zword::config::{self, HostPaths, UserConfig};
use zword::config_check::{self, CheckEnv};
use zword::ZwordApp;

use common::{
    call_named, error_of, import_roots, stub_engine_path, text_of, value_after, zword_call,
    TestEnv,
};

fn write_config(env: &TestEnv, name: &str, value: &Value) -> PathBuf {
    let path = env.root.join(name);
    fs::write(&path, value.to_string()).expect("write config");
    path
}

fn write_prebuild_record(env: &TestEnv, version: &str) -> PathBuf {
    let path = env.root.join("payload").join("prebuild.json");
    fs::create_dir_all(path.parent().expect("payload dir")).expect("payload dir");
    fs::write(
        &path,
        json!({
            "schema": 1,
            "engine": "zword",
            "version": version,
            "tag": format!("v{version}"),
            "platform": "x86_64-pc-windows-msvc"
        })
        .to_string(),
    )
    .expect("write record");
    path
}

fn check_env(env: &TestEnv) -> CheckEnv {
    CheckEnv {
        engine: env.config.engine.clone(),
        prebuild: write_prebuild_record(env, "0.2.6"),
        data_dir: env.root.join("data"),
    }
}

/// 运行期解析需要的宿主事实（引擎指向 stub，data 目录单独给）。
fn host_paths(env: &TestEnv, data_dir: &Path) -> HostPaths {
    HostPaths {
        engine: stub_engine_path(),
        data_dir: Some(data_dir.to_path_buf()),
        temp_dir: Some(env.temp.clone()),
    }
}

#[test]
fn bundled_config_template_and_schema_match_the_documented_keys() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(root.join("package/manifest.json")).expect("manifest"),
    )
    .expect("manifest json");
    assert_eq!(manifest["config"], json!("config/config.json"));
    assert_eq!(manifest["configSchema"], json!("config.schema.json"));
    assert_eq!(manifest["configCheck"]["path"], json!("payload/bin/zword"));
    assert_eq!(manifest["configCheck"]["args"], json!(["--check-config"]));

    let template: Value = serde_json::from_str(
        &fs::read_to_string(root.join("package/config/config.json")).expect("config template"),
    )
    .expect("config template json");
    let mut template_keys: Vec<String> = template
        .as_object()
        .expect("template object")
        .keys()
        .cloned()
        .collect();
    template_keys.sort();
    let mut documented: Vec<String> = config::CONFIG_KEYS
        .iter()
        .map(|key| key.to_string())
        .collect();
    documented.sort();
    assert_eq!(template_keys, documented, "模板键集合与规格一致");

    // 模板里的默认值就是规格默认值，且模板原样解析出来等于默认配置。
    assert_eq!(template["store_dir"], json!(""));
    assert_eq!(template["budget_ms"], json!(5000));
    assert_eq!(template["timeout_ms"], json!(120_000));
    assert_eq!(template["allow_roots"], json!([]));
    assert_eq!(template["strict_path_trust"], json!(false));
    assert_eq!(
        UserConfig::parse(&template.to_string()).expect("template parses"),
        UserConfig::default()
    );

    let schema: Value = serde_json::from_str(
        &fs::read_to_string(root.join("package/config.schema.json")).expect("config schema"),
    )
    .expect("config schema json");
    assert_eq!(schema["schema"], json!(2));
    assert_eq!(schema["format"], json!("json"));
    let fields = schema["fields"].as_array().expect("schema fields");
    let mut schema_keys: Vec<String> = fields
        .iter()
        .map(|field| field["key"].as_str().expect("field key").to_string())
        .collect();
    schema_keys.sort();
    assert_eq!(schema_keys, documented, "schema 字段集合与规格一致");

    let field = |key: &str| {
        fields
            .iter()
            .find(|field| field["key"] == json!(key))
            .unwrap_or_else(|| panic!("schema 里没有 {key}"))
    };
    // 范围用规格里写死的数字，不是拿代码常量比（否则 schema 与常量一起漂移也能绿）。
    assert_eq!(field("budget_ms")["type"], json!("integer"));
    assert_eq!(field("budget_ms")["min"], json!(100));
    assert_eq!(field("budget_ms")["max"], json!(600_000));
    assert_eq!(field("budget_ms")["default"], json!(5000));
    assert_eq!(field("timeout_ms")["type"], json!("integer"));
    assert_eq!(field("timeout_ms")["min"], json!(1_000));
    assert_eq!(field("timeout_ms")["max"], json!(3_600_000));
    assert_eq!(field("timeout_ms")["default"], json!(120_000));
    assert_eq!(field("store_dir")["type"], json!("string"));
    assert_eq!(field("store_dir")["default"], json!(""));
    assert_eq!(field("strict_path_trust")["type"], json!("bool"));
    assert_eq!(field("strict_path_trust")["default"], json!(false));
    assert_eq!(field("allow_roots")["type"], json!("array"));
    assert_eq!(field("allow_roots")["items"]["type"], json!("string"));
    assert_eq!(field("allow_roots")["default"], json!([]));
}

#[test]
fn empty_config_parses_to_the_documented_defaults() {
    let user = UserConfig::parse("{}").expect("空对象 = 全部默认值");
    assert_eq!(user, UserConfig::default());
    assert_eq!(user.budget_ms, 5000);
    assert_eq!(user.timeout_ms, 120_000);
    assert!(user.allow_roots.is_empty(), "默认放行任意可读本地路径");
    assert!(!user.strict_path_trust);
    assert!(user.store_dir.is_none(), "默认 store 由插件按 data 目录推导");
}

#[test]
fn every_documented_key_parses() {
    let env = TestEnv::new("cfg-full", 120_000);
    let samples = env.root.join("samples");
    fs::create_dir_all(&samples).expect("samples");
    let store = env.root.join("my-store");
    let user = UserConfig::parse(
        &json!({
            "store_dir": store.to_string_lossy(),
            "budget_ms": 8000,
            "timeout_ms": 300_000,
            "allow_roots": [samples.to_string_lossy()],
            "strict_path_trust": true
        })
        .to_string(),
    )
    .expect("合法配置");
    assert_eq!(user.store_dir, Some(store));
    assert_eq!(user.budget_ms, 8000);
    assert_eq!(user.timeout_ms, 300_000);
    assert_eq!(user.allow_roots, vec![samples]);
    assert!(user.strict_path_trust);
}

#[test]
fn unknown_keys_are_rejected_and_the_error_lists_the_known_keys() {
    let error = UserConfig::parse(r#"{"storeDir": "C:/zword/store"}"#).unwrap_err();
    assert!(error.contains("storeDir"), "点名未知键：{error}");
    for key in config::CONFIG_KEYS {
        assert!(error.contains(key), "已知键列表里点名 {key}：{error}");
    }
}

#[test]
fn out_of_range_and_wrong_typed_values_are_rejected() {
    for (text, needle) in [
        (r#"{"budget_ms": 0}"#, "budget_ms"),
        (r#"{"budget_ms": 600001}"#, "budget_ms"),
        (r#"{"budget_ms": "5000"}"#, "budget_ms"),
        (r#"{"timeout_ms": 999}"#, "timeout_ms"),
        (r#"{"timeout_ms": 3600001}"#, "timeout_ms"),
        (r#"{"timeout_ms": -1}"#, "timeout_ms"),
        (r#"{"strict_path_trust": "yes"}"#, "strict_path_trust"),
        (r#"{"store_dir": 5}"#, "store_dir"),
        (r#"{"allow_roots": "C:/samples"}"#, "allow_roots"),
        (r#"{"allow_roots": [1]}"#, "allow_roots"),
        (r#"{"allow_roots": ["samples/relative"]}"#, "allow_roots"),
        (r#"{"store_dir": "store/relative"}"#, "store_dir"),
        (r#"[1, 2, 3]"#, "JSON 对象"),
        ("not json", "JSON"),
    ] {
        let error = UserConfig::parse(text)
            .err()
            .unwrap_or_else(|| panic!("{text} 应当被拒绝"));
        assert!(error.contains(needle), "{text} → {error}");
    }
    // 边界值本身合法。
    UserConfig::parse(r#"{"budget_ms": 100, "timeout_ms": 1000}"#).expect("下界合法");
    UserConfig::parse(r#"{"budget_ms": 600000, "timeout_ms": 3600000}"#).expect("上界合法");
}

#[test]
fn self_check_rejects_missing_or_non_directory_allow_roots_and_file_store_dir() {
    let env = TestEnv::new("cfg-paths", 120_000);

    let missing = env.root.join("no-such-samples");
    let user = UserConfig::parse(
        &json!({"allow_roots": [missing.to_string_lossy()]}).to_string(),
    )
    .expect("路径存在性不在纯解析里判断");
    let error = user.validate_paths().unwrap_err();
    assert!(error.contains("allow_roots"), "{error}");
    assert!(error.contains("no-such-samples"), "点名那个不存在的目录：{error}");

    let file = env.root.join("a-file");
    fs::write(&file, b"x").expect("fixture file");
    let user =
        UserConfig::parse(&json!({"allow_roots": [file.to_string_lossy()]}).to_string()).unwrap();
    let error = user.validate_paths().unwrap_err();
    assert!(error.contains("allow_roots") && error.contains("目录"), "{error}");

    let user =
        UserConfig::parse(&json!({"store_dir": file.to_string_lossy()}).to_string()).unwrap();
    let error = user.validate_paths().unwrap_err();
    assert!(error.contains("store_dir") && error.contains("文件"), "{error}");

    // 合法路径通过；自检不创建任何目录。
    let samples = env.root.join("samples");
    fs::create_dir_all(&samples).expect("samples");
    let future_store = env.root.join("future-store");
    let user = UserConfig::parse(
        &json!({
            "allow_roots": [samples.to_string_lossy()],
            "store_dir": future_store.to_string_lossy()
        })
        .to_string(),
    )
    .unwrap();
    user.validate_paths().expect("合法路径");
    assert!(!future_store.exists(), "自检不得创建 store 目录");
    assert!(!env.store.exists(), "自检不得碰默认 store 目录");
}

#[test]
fn config_check_accepts_a_good_config_without_a_session_store_writes_or_network() {
    let env = TestEnv::new("check-good", 120_000);
    let samples = env.root.join("samples");
    fs::create_dir_all(&samples).expect("samples");
    let store = env.root.join("configured-store");
    let cfg = write_config(
        &env,
        "good.json",
        &json!({
            "store_dir": store.to_string_lossy(),
            "budget_ms": 8000,
            "timeout_ms": 300000,
            "allow_roots": [samples.to_string_lossy()],
            "strict_path_trust": true
        }),
    );

    let summary = config_check::check_config_file(&cfg, &check_env(&env)).expect("好配置通过");
    assert!(summary.contains("engine_version=0.2.6"), "{summary}");
    assert!(summary.contains("budget_ms=8000"), "{summary}");
    assert!(summary.contains("timeout_ms=300000"), "{summary}");
    assert!(summary.contains("strict_path_trust=true"), "{summary}");
    assert!(
        summary.contains(&store.to_string_lossy().into_owned()),
        "摘要里报出实际生效的 store：{summary}"
    );

    // 不启动引擎 MCP 会话：stub 引擎只在被当 MCP 子进程跑时才写日志，而日志在 store 里。
    assert!(
        env.log_entries().is_empty(),
        "configCheck 不得启动引擎 MCP 会话：{:?}",
        env.log_entries()
    );
    assert!(!env.log_path().exists());
    // 不写 store、不建目录。
    assert!(!store.exists(), "configCheck 不得创建配置里的 store 目录");
    assert!(!env.store.exists(), "configCheck 不得创建默认 store 目录");
    assert!(!env.temp.exists(), "configCheck 不得建临时目录或写 blob");
    // 「不碰网络」由构造保证（这条路径上没有任何网络代码，只读本地文件 + 跑引擎的
    // `--version`），没有可观察的断言能证明"没发包"，这里只钉住上面那几条副作用。
}

#[test]
fn config_check_accepts_an_empty_config_and_reports_the_defaults() {
    let env = TestEnv::new("check-empty", 120_000);
    let cfg = write_config(&env, "empty.json", &json!({}));
    let summary = config_check::check_config_file(&cfg, &check_env(&env)).expect("空配置按默认值工作");
    assert!(summary.contains("budget_ms=5000"), "{summary}");
    assert!(summary.contains("timeout_ms=120000"), "{summary}");
    assert!(summary.contains("strict_path_trust=false"), "{summary}");
    assert!(summary.contains("任意可读本地路径"), "{summary}");
    assert!(
        summary.contains(&env.root.join("data").join("zs").to_string_lossy().into_owned()),
        "默认 store 落在插件 data 下的短路径子目录：{summary}"
    );
    assert!(!env.root.join("data").exists(), "校验不得创建 data 目录");
}

#[test]
fn config_check_rejects_bad_configs_and_names_the_offending_key() {
    let env = TestEnv::new("check-bad", 120_000);
    let samples = env.root.join("samples");
    fs::create_dir_all(&samples).expect("samples");
    let file = env.root.join("a-file");
    fs::write(&file, b"x").expect("fixture file");
    let check = check_env(&env);

    for (name, value, needles) in [
        (
            "unknown.json",
            json!({"storeDir": "C:/zword/store"}),
            vec!["storeDir", "store_dir"],
        ),
        ("budget.json", json!({"budget_ms": 1}), vec!["budget_ms"]),
        (
            "budget-high.json",
            json!({"budget_ms": 600001}),
            vec!["budget_ms"],
        ),
        (
            "timeout.json",
            json!({"timeout_ms": 10}), // 低于 1000ms 下界
            vec!["timeout_ms"],
        ),
        (
            "relative-root.json",
            json!({"allow_roots": ["samples/relative"]}),
            vec!["allow_roots", "绝对路径"],
        ),
        (
            "missing-root.json",
            json!({"allow_roots": [env.root.join("nope").to_string_lossy()]}),
            vec!["allow_roots", "nope"],
        ),
        (
            "relative-store.json",
            json!({"store_dir": "store/relative"}),
            vec!["store_dir", "绝对路径"],
        ),
        (
            "file-store.json",
            json!({"store_dir": file.to_string_lossy()}),
            vec!["store_dir", "文件"],
        ),
    ] {
        let cfg = write_config(&env, name, &value);
        let error = config_check::check_config_file(&cfg, &check)
            .err()
            .unwrap_or_else(|| panic!("{name} 应当被 configCheck 拒绝"));
        for needle in needles {
            assert!(error.contains(needle), "{name} → {error}");
        }
        assert!(
            error.contains(&cfg.to_string_lossy().into_owned()),
            "{name} 的错误里点名配置文件：{error}"
        );
    }

    // 好配置在同一份 CheckEnv 上仍然通过（证明拒绝不是因为环境）。
    let good = write_config(
        &env,
        "still-good.json",
        &json!({"allow_roots": [samples.to_string_lossy()]}),
    );
    config_check::check_config_file(&good, &check).expect("好配置通过");
}

#[test]
fn config_check_rejects_a_missing_engine_and_a_prebuild_version_mismatch() {
    let env = TestEnv::new("check-engine", 120_000);
    let cfg = write_config(&env, "empty.json", &json!({}));
    let mut check = check_env(&env);

    check.engine = env.root.join("payload/bin/zword-mcp.exe");
    let error = config_check::check_config_file(&cfg, &check).unwrap_err();
    assert!(error.contains("找不到内置 zword 引擎"), "{error}");
    assert!(error.contains("zword-mcp.exe"), "给出期望路径：{error}");

    // 引擎在，但随包记录里的版本与引擎自报的不一致。
    check.engine = stub_engine_path();
    check.prebuild = write_prebuild_record(&env, "0.2.7");
    let error = config_check::check_config_file(&cfg, &check).unwrap_err();
    assert!(error.contains("0.2.6"), "引擎自报版本：{error}");
    assert!(error.contains("0.2.7"), "记录里的版本：{error}");
    assert!(error.contains("不一致"), "{error}");

    // 记录本身缺失时也要给可操作的原因，而不是"缺引擎"。
    check.prebuild = env.root.join("payload/absent.json");
    let error = config_check::check_config_file(&cfg, &check).unwrap_err();
    assert!(error.contains("prebuild"), "{error}");
}

#[test]
fn launch_args_derive_from_config_with_mutually_exclusive_path_flags() {
    let env = TestEnv::new("cfg-args", 120_000);
    let data = env.root.join("data");

    // 空配置 → 默认值：放行任意可读本地路径，不给 --import-root / --strict-path-trust。
    let default = config::resolve_config(&host_paths(&env, &data), Some("{}"))
        .expect("空配置合法");
    let args = default.launch_args();
    assert!(args.contains(&"--allow-path-open".to_string()), "{args:?}");
    assert!(import_roots(&args).is_empty(), "{args:?}");
    assert!(!args.iter().any(|arg| arg == "--strict-path-trust"));
    assert!(!args.iter().any(|arg| arg == "--tools"), "{args:?}");
    assert!(args.contains(&"--no-local-session".to_string()), "{args:?}");
    assert_eq!(
        value_after(&args, "--call-budget-ms"),
        Some("5000".to_string()),
        "{args:?}"
    );
    assert_eq!(
        value_after(&args, "--store"),
        Some(data.join("zs").to_string_lossy().into_owned()),
        "默认 store 在插件 data 下的短路径子目录：{args:?}"
    );
    assert_eq!(default.budget_ms, 5000);
    assert_eq!(default.timeout_ms, 120_000, "默认硬超时 120s");
    assert!(default.allow_roots.is_empty());
    assert!(!default.strict_path_trust);

    // 白名单 + 严格信任 + 自定义预算/超时/store。
    let root_a = env.root.join("root-a");
    let root_b = env.root.join("root-b");
    fs::create_dir_all(&root_a).expect("root a");
    fs::create_dir_all(&root_b).expect("root b");
    let store = env.root.join("my-store");
    let custom = config::resolve_config(
        &host_paths(&env, &data),
        Some(
            &json!({
                "store_dir": store.to_string_lossy(),
                "budget_ms": 9000,
                "timeout_ms": 60000,
                "allow_roots": [root_a.to_string_lossy(), root_b.to_string_lossy()],
                "strict_path_trust": true
            })
            .to_string(),
        ),
    )
    .expect("合法配置");
    let args = custom.launch_args();
    assert!(
        !args.iter().any(|arg| arg == "--allow-path-open"),
        "白名单模式下不能同时放行任意路径：{args:?}"
    );
    assert_eq!(
        import_roots(&args),
        vec![
            root_a.to_string_lossy().into_owned(),
            root_b.to_string_lossy().into_owned()
        ],
        "每个根一个 --import-root：{args:?}"
    );
    assert!(args.contains(&"--strict-path-trust".to_string()), "{args:?}");
    assert_eq!(value_after(&args, "--call-budget-ms"), Some("9000".to_string()));
    assert_eq!(
        value_after(&args, "--store"),
        Some(store.to_string_lossy().into_owned())
    );
    assert!(args.contains(&"--no-local-session".to_string()));
    assert_eq!(custom.budget_ms, 9000);
    assert_eq!(custom.timeout_ms, 60_000);

    // strict_path_trust 关掉时不给这个开关。
    let plain = config::resolve_config(
        &host_paths(&env, &data),
        Some(&json!({"allow_roots": [root_a.to_string_lossy()]}).to_string()),
    )
    .expect("合法配置");
    let args = plain.launch_args();
    assert!(!args.iter().any(|arg| arg == "--strict-path-trust"), "{args:?}");
    assert!(!args.iter().any(|arg| arg == "--allow-path-open"));
    assert_eq!(import_roots(&args), vec![root_a.to_string_lossy().into_owned()]);
}

#[test]
fn runtime_rejects_illegal_config_instead_of_falling_back_to_defaults() {
    let env = TestEnv::new("cfg-runtime-bad", 120_000);
    let data = env.root.join("data");
    let file = env.root.join("a-file");
    fs::write(&file, b"x").expect("fixture file");

    for (text, needle) in [
        (r#"{"budget_ms": 5}"#.to_string(), "budget_ms"),
        (
            json!({"allow_roots": [env.root.join("gone").to_string_lossy()]}).to_string(),
            "allow_roots",
        ),
        (
            json!({"store_dir": file.to_string_lossy()}).to_string(),
            "store_dir",
        ),
        (r#"{"nope": true}"#.to_string(), "nope"),
    ] {
        let error = config::resolve_config(&host_paths(&env, &data), Some(&text))
            .err()
        .unwrap_or_else(|| panic!("{text} 应当被运行期拒绝"));
        assert!(error.contains(needle), "{text} → {error}");
    }
    assert!(!data.exists(), "非法配置不得创建 store 目录");
}

#[test]
fn plugin_config_file_is_resolved_from_the_host_candidate_then_the_install_dir() {
    let explicit = PathBuf::from("candidate.json");
    assert_eq!(
        config::resolve_config_path(Some(&explicit), Some(Path::new("install"))),
        Some(explicit),
        "宿主递过来的候选配置优先"
    );
    assert_eq!(config::resolve_config_path(None, None), None);

    let env = TestEnv::new("cfg-path", 120_000);
    let install = env.root.join("install");
    fs::create_dir_all(&install).expect("install dir");
    assert_eq!(
        config::resolve_config_path(None, Some(&install)),
        Some(install.join("config")),
        "安装目录下没有 config 时仍指向它（缺失 = 默认值）"
    );

    // 安装目录本身就是版本目录时，活动配置在上一级。
    fs::write(install.join("config"), "{}").expect("config");
    let version_dir = install.join("0.1.0");
    fs::create_dir_all(&version_dir).expect("version dir");
    assert_eq!(
        config::resolve_config_path(None, Some(&version_dir)),
        Some(install.join("config"))
    );
}

#[test]
fn runtime_load_uses_defaults_without_a_config_and_reports_a_bad_config_file() {
    let env = TestEnv::new("cfg-load", 120_000);
    let context = Context::from_env();

    let default = config::load_config_file(&context, None).expect("没有配置文件 = 默认值");
    assert_eq!(default.budget_ms, 5000);
    assert_eq!(default.timeout_ms, 120_000);
    assert!(default.allow_roots.is_empty());
    assert!(!default.strict_path_trust);

    let missing = env.root.join("absent-config");
    let default = config::load_config_file(&context, Some(&missing)).expect("缺文件 = 默认值");
    assert_eq!(default.budget_ms, 5000);

    let good = write_config(&env, "good.json", &json!({"budget_ms": 7000}));
    let loaded = config::load_config_file(&context, Some(&good)).expect("好配置");
    assert_eq!(loaded.budget_ms, 7000);

    let bad = write_config(&env, "bad.json", &json!({"budget_ms": 1}));
    let error = config::load_config_file(&context, Some(&bad)).unwrap_err();
    assert!(error.contains("budget_ms"), "{error}");
    assert!(
        error.contains(&bad.to_string_lossy().into_owned()),
        "点名配置文件：{error}"
    );
    assert!(error.contains("改正"), "提示改配置：{error}");
}

#[test]
fn default_store_dir_is_created_empty_under_plugin_data_on_first_need() {
    let env = TestEnv::new("cfg-store", 120_000);
    let data = env.root.join("plugin-data");
    let config = config::resolve_config(&host_paths(&env, &data), Some("{}")).expect("空配置");
    assert_eq!(
        config.store_dir,
        data.join(config::STORE_SUBDIR),
        "默认 store = 插件 data 下的短路径子目录"
    );
    assert!(
        config::STORE_SUBDIR.len() <= 8,
        "子目录要短（Windows 上 store 内部路径可能超 MAX_PATH）"
    );
    assert!(!config.store_dir.exists(), "解析配置时不预先创建 store 目录");

    config.ensure_store().expect("首次需要时创建");
    assert!(config.store_dir.is_dir());
    let entries: Vec<_> = fs::read_dir(&config.store_dir)
        .expect("store dir")
        .collect::<Result<_, _>>()
        .expect("read store");
    assert!(entries.is_empty(), "首次创建为空目录，不预放任何文件");
}

#[test]
fn empty_config_keeps_capability_paths_working_with_default_launch_args() {
    let env = TestEnv::new("cfg-app-default", 120_000);
    let context = Context::from_env();
    // 与 TestEnv::store（<root>/data/zs）对齐：stub 引擎把日志写在 `--store` 里。
    let data = env.root.join("data");
    let config = config::resolve_config(&host_paths(&env, &data), Some("{}")).expect("空配置");
    let app = ZwordApp::from_config_result(&context, Ok(config));

    // 不给配置也要能走通引擎能力（此票唯一的引擎能力是 zword_call，其余 8 个能力
    // 由后续票在同一个配置管线上加；启动参数对全部引擎能力共用）。
    let ok = text_of(zword_call(&app, json!({"tool": "echo", "arguments": {"k": 1}})));
    assert!(ok.contains("echo"), "{ok}");
    assert_eq!(env.start_pids().len(), 1, "stub 引擎被拉起一次");

    let argv = env.start_argv();
    assert!(argv.contains(&"--allow-path-open".to_string()), "{argv:?}");
    assert!(import_roots(&argv).is_empty(), "{argv:?}");
    assert!(!argv.iter().any(|arg| arg == "--strict-path-trust"), "{argv:?}");
    assert!(!argv.iter().any(|arg| arg == "--tools"), "{argv:?}");
    assert!(argv.contains(&"--no-local-session".to_string()), "{argv:?}");
    assert_eq!(
        value_after(&argv, "--call-budget-ms"),
        Some("5000".to_string()),
        "{argv:?}"
    );
    assert_eq!(
        value_after(&argv, "--store"),
        Some(data.join(config::STORE_SUBDIR).to_string_lossy().into_owned()),
        "默认 store 落在插件 data 下：{argv:?}"
    );
    assert!(
        data.join(config::STORE_SUBDIR).is_dir(),
        "默认 store 在首次需要时被创建"
    );
}

#[test]
fn runtime_illegal_config_returns_a_clear_error_and_never_spawns_the_engine() {
    let env = TestEnv::new("cfg-app-bad", 120_000);
    let context = Context::from_env();
    let data = env.root.join("data");
    let resolved = config::resolve_config(&host_paths(&env, &data), Some(r#"{"budget_ms": 5}"#));
    assert!(resolved.is_err(), "非法配置应当是错误");
    let app = ZwordApp::from_config_result(&context, resolved);

    let error = error_of(zword_call(&app, json!({"tool": "echo"})));
    assert!(error.contains("budget_ms"), "{error}");
    assert!(error.contains("改正") && error.contains("配置"), "提示改配置：{error}");
    assert!(env.start_pids().is_empty(), "非法配置不得启动引擎");
    assert!(!env.log_path().exists(), "非法配置不得触碰 store");
    assert!(!data.exists(), "非法配置不得创建 store 目录");

    // runtime 能力不受配置影响。
    let pong = text_of(call_named(
        &app,
        "ping",
        json!({"message": "still here"}),
    ));
    assert!(pong.contains("still here"), "{pong}");
    let status = ParallelPlugin::status(&app).unwrap_or_default();
    assert!(status.contains("配置非法"), "{status}");
}

#[test]
fn upstream_store_acl_rejection_is_returned_verbatim_with_a_store_dir_hint() {
    let env = TestEnv::new("cfg-acl", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let raw =
        r#"{"status":"error","message":"store dir ACL hardening failed: icacls denied private ACL"}"#;
    let error = error_of(zword_call(&app, json!({"tool": "fail", "arguments": {"text": raw}})));
    assert!(error.contains(raw), "上游原始说明原样回传：{error}");
    assert!(error.contains("store_dir"), "附改 store_dir 的提示：{error}");
    assert!(error.contains("不会自动搬"), "插件不自动搬目录：{error}");

    // 真机 v0.2.6 的工具级拒绝原文（采样自 store 目录被 Windows access-control
    // 检查拒绝时）：里面没有 acl/icacls，只有 `access-control`（见 README 对齐结论）。
    let sampled = r#"{"message":"the server's store or output location failed the Windows access-control check, so nothing can be written there. Only the person who runs the server can fix this, and no tool call can: zword-mcp printed the folder, the principal that holds rights on it and the exact commands on its standard error at start-up, and `zword-mcp setup --print` shows them again. See \"Windows: when Zword refuses a folder\" in docs/install.md","status":"failed"}"#;
    let error = error_of(zword_call(
        &app,
        json!({"tool": "fail", "arguments": {"text": sampled}}),
    ));
    assert!(error.contains(sampled), "真机原文原样回传：{error}");
    assert!(
        error.contains("store_dir"),
        "真机这段拒绝文案也要触发 store_dir 提示：{error}"
    );

    // 与 ACL 无关的上游错误不加这句提示（保持原样）。
    let unrelated = r#"{"status":"error","message":"未知参数 foo，可接受：path/binary_id"}"#;
    let error = error_of(zword_call(
        &app,
        json!({"tool": "fail", "arguments": {"text": unrelated}}),
    ));
    assert!(error.contains(unrelated), "{error}");
    assert!(!error.contains("store_dir"), "{error}");
}

/// bridge 级失败（子进程崩溃、协议错位）的错误上下文会把引擎 stderr 尾部整段拼进来；
/// 引擎启动时对「父目录别的账户也能改、但仍在继续」只往 stderr 写 ACL 说明（那是提示
/// 不是拒绝）。这种上下文不该被当成「store 被拒」而挂上改 `store_dir` 的提示。
#[test]
fn bridge_failure_that_only_relays_engine_stderr_does_not_get_the_store_dir_hint() {
    let env = TestEnv::new("cfg-acl-stderr", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let warning = r#"zword-mcp: Windows access-control check refused "C:\data": its access list gives create files / write data to S-1-5-32-545 (account BUILTIN\Users). Zword continues: the store folder and the files it creates are private to your account"#;
    let error = error_of(zword_call(
        &app,
        json!({"tool": "crash", "arguments": {"stderr": warning}}),
    ));
    assert!(
        error.contains("access-control check refused"),
        "错误上下文照旧带引擎 stderr 尾部：{error}"
    );
    assert!(
        !error.contains("store_dir"),
        "崩溃/协议类失败不该挂改 store_dir 的提示（stderr 里的 ACL 说明不是拒绝）：{error}"
    );
}

/// manifest `configCheck` 的宿主入口：`payload/bin/zword --check-config` 按
/// `SVCD_CONFIG` 校验候选配置，退出码 0/1，原因写 stderr。
#[test]
fn check_config_cli_walks_the_installed_payload_layout() {
    let env = TestEnv::new("cfg-cli", 120_000);
    let payload = env.root.join("payload");
    let bin = payload.join("bin");
    fs::create_dir_all(&bin).expect("payload/bin");
    let host_bin = bin.join(if cfg!(windows) { "zword.exe" } else { "zword" });
    fs::copy(env!("CARGO_BIN_EXE_zword"), &host_bin).expect("copy host binary");
    fs::copy(stub_engine_path(), bin.join(config::ENGINE_FILE)).expect("copy stub engine");
    fs::write(
        payload.join(config::PREBUILD_RECORD),
        json!({"schema": 1, "engine": "zword", "version": "0.2.6"}).to_string(),
    )
    .expect("prebuild record");

    let run = |config: &Path| {
        std::process::Command::new(&host_bin)
            .arg("--check-config")
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("SystemRoot", std::env::var("SystemRoot").unwrap_or_default())
            .env("SVCD_CONFIG", config)
            .output()
            .expect("run --check-config")
    };

    let good = write_config(&env, "good.json", &json!({"budget_ms": 8000}));
    let output = run(&good);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "好配置退出 0：{stderr}");
    assert!(stdout.contains("engine_version=0.2.6"), "{stdout}");
    assert!(stdout.contains("budget_ms=8000"), "{stdout}");
    assert!(!env.log_path().exists(), "校验不得启动引擎 MCP 会话或写 store");

    let bad = write_config(&env, "bad.json", &json!({"budget_ms": 5}));
    let output = run(&bad);
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(!output.status.success(), "坏配置退出非 0");
    assert!(stderr.contains("budget_ms"), "{stderr}");
    assert!(stderr.contains("改正"), "原因要可操作：{stderr}");
    assert!(!env.log_path().exists(), "坏配置也不得触碰 store");
}

#[test]
fn blank_config_file_counts_as_empty_config_and_uses_defaults() {
    let env = TestEnv::new("cfg-blank", 120_000);
    let data = env.root.join("data");

    for text in ["", "   \n\t", "\n"] {
        let user = UserConfig::parse(text).expect("空白配置 = 空配置");
        assert_eq!(user, UserConfig::default(), "{text:?}");

        let config = config::resolve_config(&host_paths(&env, &data), Some(text))
            .expect("运行期把空白配置当默认值");
        assert_eq!(config.budget_ms, 5000);
        assert_eq!(config.timeout_ms, 120_000);
        assert_eq!(config.store_dir, data.join(config::STORE_SUBDIR));
    }

    let blank = env.root.join("blank-config");
    fs::write(&blank, "  \n").expect("blank config file");
    let summary = config_check::check_config_file(&blank, &check_env(&env)).expect("空白候选通过");
    assert!(summary.contains("budget_ms=5000"), "{summary}");

    let context = Context::from_env();
    let loaded = config::load_config_file(&context, Some(&blank)).expect("空白配置文件 = 默认值");
    assert_eq!(loaded.budget_ms, 5000);
}

#[test]
fn engine_version_dirs_are_compared_numerically_not_lexicographically() {
    let env = TestEnv::new("cfg-versions", 120_000);
    let plugin_root = env.root.join("zword-plugin");
    for version in ["0.9.0", "0.10.0"] {
        let bin = plugin_root.join(version).join("payload").join("bin");
        fs::create_dir_all(&bin).expect("version bin dir");
        fs::write(bin.join(config::ENGINE_FILE), b"stub").expect("engine file");
    }
    let resolved = config::resolve_engine_path(Some(&plugin_root));
    assert_eq!(
        resolved,
        plugin_root
            .join("0.10.0")
            .join("payload")
            .join("bin")
            .join(config::ENGINE_FILE),
        "0.10.0 比 0.9.0 新，不能被字符串序判反"
    );
}

#[test]
fn config_path_falls_back_to_the_install_parent_only_from_a_version_dir() {
    let env = TestEnv::new("cfg-parent", 120_000);
    let plugin_root = env.root.join("zword-plugin");
    let version_dir = plugin_root.join("0.1.0");
    fs::create_dir_all(&version_dir).expect("version dir");
    // 插件根下有一份 config（属 <plugin>/0.1.0 的安装形态）。
    fs::write(plugin_root.join("config"), "{}").expect("root config");
    // 插件根之外还有一份同名的 config：不能因为安装目录是插件根就去读它。
    fs::write(env.root.join("config"), r#"{"budget_ms": 1}"#).expect("stranger config");

    assert_eq!(
        config::resolve_config_path(None, Some(&version_dir)),
        Some(plugin_root.join("config")),
        "版本目录 → 上一级插件根下的 config"
    );
    assert_eq!(
        config::resolve_config_path(None, Some(&plugin_root)),
        Some(plugin_root.join("config")),
        "插件根 → 自己的 config，不往上越界"
    );

    // 插件根下没有 config 时，安装目录是插件根也不去读外部同名文件。
    fs::remove_file(plugin_root.join("config")).expect("remove root config");
    assert_eq!(
        config::resolve_config_path(None, Some(&plugin_root)),
        Some(plugin_root.join("config")),
        "指向自己那缺失的 config（缺失 = 默认值），不去读上一级的陌生文件"
    );
    assert_eq!(
        config::resolve_config_path(None, Some(&version_dir)),
        Some(version_dir.join("config"))
    );
}
