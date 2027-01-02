//! 票 07 workbench 领域/能力测试（真实文件系统 + 假 flow 宿主 + 真实后台任务）。

use std::collections::{BTreeMap, BTreeSet};
use std::cell::RefCell;
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::flows::{self, FlowHost};
use super::store;
use super::tracker::TrackerHost;
use super::{call, Workbench};
use crate::components::Paths;
use crate::flow_worker::DomainActions;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static TEST_ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn test_root_base() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-tmp")
}

fn unique_temp_root(label: &str) -> PathBuf {
    let root = test_root_base().join(format!(
        "{label}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default(),
        TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("temp root");
    root
}

fn temp_dir(label: &str) -> PathBuf {
    let root = TEST_ROOT
        .with(|cell| cell.borrow().clone())
        .expect("temp_dir 必须在 paths() 守卫生命周期内调用");
    let dir = root.join(format!(
        "{label}-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

struct TestPaths {
    inner: Paths,
    root: PathBuf,
}

struct TempRoot {
    path: PathBuf,
}

fn remove_temp_root(root: &Path) {
    for attempt in 0..20 {
        if fs::remove_dir_all(root).is_ok() {
            return;
        }
        if attempt < 19 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

impl Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        remove_temp_root(&self.path);
    }
}

fn temp_root(label: &str) -> TempRoot {
    TempRoot {
        path: unique_temp_root(label),
    }
}

impl Deref for TestPaths {
    type Target = Paths;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl Drop for TestPaths {
    fn drop(&mut self) {
        TEST_ROOT.with(|cell| {
            let mut current = cell.borrow_mut();
            if current.as_deref() == Some(self.root.as_path()) {
                *current = None;
            }
        });
        remove_temp_root(&self.root);
    }
}

fn paths() -> TestPaths {
    let root = unique_temp_root("workbench");
    let data = root.join("data");
    fs::create_dir_all(&data).expect("data dir");
    TEST_ROOT.with(|cell| *cell.borrow_mut() = Some(root.clone()));
    TestPaths {
        inner: Paths {
            web: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("package")
                .join("payload")
                .join("web"),
            data,
        },
        root,
    }
}

fn workbench(paths: &Paths) -> Workbench {
    Workbench::with_tracker(paths, Arc::new(FakeTracker::default()))
}

fn workbench_with_tracker(paths: &Paths, tracker: Arc<FakeTracker>) -> Workbench {
    Workbench::with_tracker(paths, tracker)
}

#[derive(Default)]
struct FakeTracker {
    state: Mutex<FakeTrackerState>,
}

#[derive(Default)]
struct FakeTrackerState {
    snapshot: Value,
    detail_bodies: BTreeMap<String, String>,
    detail_comments: BTreeMap<String, Value>,
    comments: Vec<(String, String)>,
}

impl FakeTracker {
    fn seeded(snapshot: Value) -> Arc<Self> {
        let tracker = FakeTracker::default();
        tracker.set_snapshot(snapshot);
        Arc::new(tracker)
    }

    fn set_snapshot(&self, snapshot: Value) {
        self.state.lock().unwrap().snapshot = snapshot;
    }

    /// 模拟真实 deck：snapshot 只带摘要，issue_get 才返回完整正文。
    fn set_detail_body(&self, effort: &str, key: &str, body: &str) {
        self.state
            .lock()
            .unwrap()
            .detail_bodies
            .insert(format!("{effort}:{key}"), body.to_string());
    }

    fn set_detail_comments(&self, effort: &str, key: &str, comments: Value) {
        self.state
            .lock()
            .unwrap()
            .detail_comments
            .insert(format!("{effort}:{key}"), comments);
    }

    fn comments(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().comments.clone()
    }

    fn ticket_status(&self, effort: &str, number: u64) -> String {
        let state = self.state.lock().unwrap();
        state
            .snapshot
            .get("efforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|row| row.get("slug").and_then(Value::as_str) == Some(effort))
            .and_then(|row| row.get("issues"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|issue| issue.get("number").and_then(Value::as_u64) == Some(number))
            .and_then(|issue| issue.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }
}

fn closed_status(status: &str) -> bool {
    matches!(
        status.to_ascii_lowercase().as_str(),
        "done" | "closed" | "resolved" | "cancelled" | "canceled" | "wontfix" | "completed" | "fixed" | "archived"
    )
}

fn deck_snapshot(
    effort: &str,
    spec: Option<&str>,
    tickets: &[(u64, &str, &str, &[u64], Option<&str>)],
) -> Value {
    let ids: BTreeMap<u64, String> = tickets
        .iter()
        .map(|(number, ..)| {
            (
                *number,
                format!(".scratch/{effort}/issues/{number:02}-ticket-{number}.md"),
            )
        })
        .collect();
    let issues: Vec<Value> = tickets
        .iter()
        .map(|(number, title, status, blockers, wayfinder)| {
            let id = ids.get(number).cloned().unwrap_or_default();
            let blocked_by_ids: Vec<String> = blockers
                .iter()
                .filter_map(|blocker| ids.get(blocker).cloned())
                .collect();
            let labels = match wayfinder {
                Some(label) => json!([label]),
                None => json!(["ready-for-agent"]),
            };
            json!({
                "id": id,
                "path": id,
                "effort": effort,
                "number": number,
                "slug": format!("ticket-{number}"),
                "title": title,
                "status": status,
                "isOpen": !closed_status(status),
                "labels": labels,
                "assignees": [],
                "blockedBy": blockers.iter().map(|value| value.to_string()).collect::<Vec<_>>(),
                "blockedByIds": blocked_by_ids,
                "partOf": match wayfinder { Some(_) => json!(effort), None => json!(format!("{effort}/spec")) },
                "commentsCount": 0,
                "body": format!("{title} 说明"),
            })
        })
        .collect();
    let spec_doc = spec.map(|body| {
        json!({
            "path": format!(".scratch/{effort}/spec.md"),
            "title": "规格",
            "status": "open",
            "labels": [],
            "body": body,
            "open": {"kind": "file", "path": format!(".scratch/{effort}/spec.md")},
            "frontmatter": {},
        })
    });
    json!({
        "backend": "local-markdown",
        "workspace": "",
        "trackerRoot": ".scratch",
        "writable": true,
        "capabilities": {"read": true, "write": true, "comments": true, "labels": true, "create": true, "blockedBy": true},
        "efforts": [{
            "slug": effort,
            "title": effort,
            "path": format!(".scratch/{effort}"),
            "open": {"kind": "folder", "path": format!(".scratch/{effort}")},
            "map": null,
            "spec": spec_doc.unwrap_or(Value::Null),
            "issues": issues,
        }],
    })
}

impl TrackerHost for FakeTracker {
    fn snapshot(&self, _workspace: &Path) -> Result<Value, String> {
        Ok(self.state.lock().unwrap().snapshot.clone())
    }

    fn issue_get(&self, _workspace: &Path, effort: &str, key: &str) -> Result<Value, String> {
        let state = self.state.lock().unwrap();
        let mut issue = state
            .snapshot
            .get("efforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|row| row.get("slug").and_then(Value::as_str) == Some(effort))
            .and_then(|row| row.get("issues"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|issue| {
                issue.get("number").and_then(Value::as_u64).map(|n| n.to_string()) == Some(key.to_string())
                    || issue.get("id").and_then(Value::as_str) == Some(key)
            })
            .cloned()
            .ok_or_else(|| format!("fake deck: issue not found {key}"))?;
        if let Some(body) = state.detail_bodies.get(&format!("{effort}:{key}")) {
            issue["body"] = json!(body);
        }
        if let Some(comments) = state.detail_comments.get(&format!("{effort}:{key}")) {
            issue["comments"] = comments.clone();
            issue["commentCount"] = json!(comments.as_array().map(Vec::len).unwrap_or(0));
        }
        Ok(issue)
    }

    fn issue_create(&self, arguments: Value) -> Result<Value, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "issue_create args object".to_string())?;
        let effort = object
            .get("effort")
            .and_then(Value::as_str)
            .unwrap_or("demo-app")
            .to_string();
        let kind = object.get("kind").and_then(Value::as_str).unwrap_or("issue");
        let title = object.get("title").and_then(Value::as_str).unwrap_or("");
        let mut state = self.state.lock().unwrap();
        let efforts = state
            .snapshot
            .get_mut("efforts")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "snapshot has no efforts".to_string())?;
        let index = match efforts
            .iter()
            .position(|row| row.get("slug").and_then(Value::as_str) == Some(effort.as_str()))
        {
            Some(index) => index,
            None => {
                efforts.push(json!({
                    "slug": effort,
                    "title": effort,
                    "path": format!(".scratch/{effort}"),
                    "open": {"kind": "folder", "path": format!(".scratch/{effort}")},
                    "map": null,
                    "spec": null,
                    "issues": []
                }));
                efforts.len() - 1
            }
        };
        let row = &mut efforts[index];
        if matches!(kind, "map" | "spec") {
            row[kind] = json!({
                "path": format!(".scratch/{effort}/{kind}.md"),
                "title": title,
                "status": "open",
                "labels": [],
                "body": object.get("body").and_then(Value::as_str).unwrap_or(""),
                "open": {"kind": "file", "path": format!(".scratch/{effort}/{kind}.md")},
                "frontmatter": {}
            });
            return Ok(json!({
                "key": if kind == "map" { effort } else { format!("{effort}/spec") },
                "title": title,
                "type": kind
            }));
        }
        let issues = row
            .get_mut("issues")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "effort missing issues".to_string())?;
        let number = issues
            .iter()
            .filter_map(|issue| issue.get("number").and_then(Value::as_u64))
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!(".scratch/{effort}/issues/{number:02}-new.md");
        let labels = match kind {
            "bug" => json!(["bug", "needs-triage"]),
            _ => json!(["ready-for-agent"]),
        };
        issues.push(json!({
            "id": id,
            "path": id,
            "effort": effort,
            "number": number,
            "slug": "new",
            "title": title,
            "status": "open",
            "isOpen": true,
            "type": json!(if kind == "bug" { Some("bug") } else { None }),
            "labels": labels,
            "assignees": [],
            "blockedBy": [],
            "blockedByIds": [],
            "partOf": format!("{effort}/spec"),
            "commentsCount": 0,
            "body": object.get("body").cloned().unwrap_or(json!("")),
        }));
        Ok(json!({"key": number.to_string(), "title": title, "type": kind}))
    }

    fn issue_update(&self, arguments: Value) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap();
        let id = arguments.get("id").and_then(Value::as_str).unwrap_or("");
        let status = arguments
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_string);
        for effort in state
            .snapshot
            .get_mut("efforts")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(issues) = effort.get_mut("issues").and_then(Value::as_array_mut) {
                if let Some(issue) = issues.iter_mut().find(|issue| issue.get("id").and_then(Value::as_str) == Some(id)) {
                    if let Some(status) = &status {
                        issue["status"] = json!(status);
                        issue["isOpen"] = json!(!closed_status(status));
                    }
                    return Ok(json!({"issue": issue.clone()}));
                }
            }
        }
        Err(format!("fake deck: issue id not found {id}"))
    }

    fn issue_patch(&self, arguments: Value) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap();
        let key = arguments.get("key").and_then(Value::as_str).unwrap_or("");
        let close = arguments.get("close").and_then(Value::as_bool) == Some(true);
        if let Some(comment) = arguments.get("comment").and_then(Value::as_str) {
            state.comments.push((key.to_string(), comment.to_string()));
        }
        for effort in state
            .snapshot
            .get_mut("efforts")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(issues) = effort.get_mut("issues").and_then(Value::as_array_mut) {
                if let Some(issue) = issues.iter_mut().find(|issue| {
                    issue.get("number").and_then(Value::as_u64).map(|n| n.to_string()) == Some(key.to_string())
                        || issue.get("id").and_then(Value::as_str) == Some(key)
                }) {
                    if close {
                        issue["status"] = json!("resolved");
                        issue["isOpen"] = json!(false);
                    }
                    if let Some(remove) = arguments.get("removeLabels").and_then(Value::as_array) {
                        if let Some(labels) = issue.get_mut("labels").and_then(Value::as_array_mut) {
                            labels.retain(|label| {
                                !remove.iter().any(|item| item.as_str() == label.as_str())
                            });
                        }
                    }
                    if let Some(add) = arguments.get("addLabels").and_then(Value::as_array) {
                        if !issue.get("labels").is_some_and(Value::is_array) {
                            issue["labels"] = json!([]);
                        }
                        if let Some(labels) = issue.get_mut("labels").and_then(Value::as_array_mut) {
                            for label in add {
                                if !labels.iter().any(|item| item == label) {
                                    labels.push(label.clone());
                                }
                            }
                        }
                    }
                    if let Some(comments) = issue.get("commentsCount").and_then(Value::as_u64) {
                        issue["commentsCount"] = json!(comments + 1);
                    }
                    return Ok(json!({"issue": issue.clone()}));
                }
            }
        }
        Err(format!("fake deck: issue key not found {key}"))
    }
}

fn call_ok(workbench: &Workbench, host: &dyn FlowHost, name: &str, arguments: Value) -> Value {
    call(workbench, host, name, &arguments).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn call_err(workbench: &Workbench, host: &dyn FlowHost, name: &str, arguments: Value) -> String {
    call(workbench, host, name, &arguments).expect_err(&format!("{name} should fail"))
}

#[derive(Default)]
struct FakeHost {
    flows: Mutex<BTreeMap<String, (Value, String)>>,
    calls: Mutex<Vec<String>>,
    signals: Mutex<Vec<Value>>,
    cancels: Mutex<Vec<Value>>,
    retries: Mutex<Vec<Value>>,
    starts: Mutex<Vec<Value>>,
    runs: Mutex<Vec<Value>>,
    run_views: Mutex<BTreeMap<String, Value>>,
    screenshot_bytes: Mutex<Vec<u8>>,
    screenshot_urls: Mutex<Vec<String>>,
    seq: AtomicU64,
}

impl FlowHost for FakeHost {
    fn flow_def(&self, id: &str) -> Result<Option<Value>, String> {
        self.calls.lock().unwrap().push(format!("get:{id}"));
        Ok(self.flows.lock().unwrap().get(id).map(|(definition, revision)| {
            json!({ "id": id, "definition": definition, "revision": revision })
        }))
    }

    fn put_flow(&self, id: &str, definition: &Value, revision: Option<&str>) -> Result<Value, String> {
        self.calls.lock().unwrap().push(format!("put:{id}"));
        let mut flows = self.flows.lock().unwrap();
        if let Some(existing) = flows.get(id) {
            if let Some(revision) = revision {
                if existing.1 != revision {
                    return Err(format!("revision conflict for {id}"));
                }
            } else {
                return Err(format!("flow {id} exists without revision"));
            }
        }
        let next = format!("rev-{}", self.seq.fetch_add(1, Ordering::SeqCst) + 1);
        flows.insert(id.to_string(), (definition.clone(), next.clone()));
        Ok(json!({ "id": id, "revision": next }))
    }

    fn delete_flow(&self, id: &str) -> Result<Value, String> {
        self.calls.lock().unwrap().push(format!("delete:{id}"));
        self.flows
            .lock()
            .unwrap()
            .remove(id)
            .ok_or_else(|| format!("flow {id} not found"))?;
        Ok(json!({ "id": id, "deleted": true }))
    }

    fn signal_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("signal".to_string());
        self.signals.lock().unwrap().push(arguments);
        Ok(json!({ "accepted": true }))
    }

    fn list_runs(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("list_runs".to_string());
        let flow = arguments.get("flow").and_then(Value::as_str);
        let runs = self.runs.lock().unwrap().clone();
        let filtered = runs
            .into_iter()
            .filter(|run| {
                flow.is_none_or(|flow| {
                    run.get("flow")
                        .and_then(Value::as_str)
                        .is_none_or(|run_flow| run_flow == flow)
                })
            })
            .collect();
        Ok(Value::Array(filtered))
    }

    fn get_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("get_run".to_string());
        let id = arguments["id"].as_str().unwrap_or("").to_string();
        Ok(self
            .run_views
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| json!({ "run_id": id, "input": {} })))
    }

    fn pause_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push(format!(
            "pause_run:{}",
            arguments["id"].as_str().unwrap_or("")
        ));
        Ok(json!({ "accepted": true }))
    }

    fn continue_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push(format!(
            "continue_run:{}",
            arguments["id"].as_str().unwrap_or("")
        ));
        Ok(json!({ "accepted": true }))
    }

    fn retry_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push(format!(
            "retry_run:{}:{}",
            arguments["id"].as_str().unwrap_or(""),
            arguments["node"].as_str().unwrap_or("")
        ));
        self.retries.lock().unwrap().push(arguments);
        Ok(json!({ "accepted": true }))
    }

    fn cancel_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("cancel_run".to_string());
        self.cancels.lock().unwrap().push(arguments);
        Ok(json!({ "accepted": true }))
    }

    fn start_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("start_run".to_string());
        self.starts.lock().unwrap().push(arguments);
        Ok(json!({ "id": "run-new", "accepted": true }))
    }

    fn capture_url_screenshot(
        &self,
        url: &str,
        width: u32,
        height: u32,
    ) -> Result<Option<Vec<u8>>, String> {
        self.screenshot_urls
            .lock()
            .unwrap()
            .push(format!("{url}|{width}x{height}"));
        let bytes = self.screenshot_bytes.lock().unwrap().clone();
        Ok((!bytes.is_empty()).then_some(bytes))
    }
}

fn create_project(workbench: &Workbench, host: &FakeHost, kind: &str) -> (Value, PathBuf) {
    let workspace = temp_dir("workspace");
    let result = call_ok(
        workbench,
        host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": workspace.to_string_lossy(),
            "title": "Demo App",
            "kind": kind
        }),
    );
    (result, workspace)
}

fn clear_default_page_migration_marker(workspace: &Path) {
    let path = workspace.join(".workbench").join("project.json");
    let mut meta: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    meta.as_object_mut()
        .unwrap()
        .remove("default_page_migrated");
    fs::write(&path, serde_json::to_vec_pretty(&meta).unwrap()).unwrap();
}

#[test]
fn complex_project_creates_workspace_files_and_lists() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (created, workspace) = create_project(&wb, &host, "complex");
    assert_eq!(created["created"], json!(true));
    assert_eq!(created["project"]["kind"], json!("complex"));
    assert_eq!(created["project"]["slug"], json!("demo-app"));
    assert!(workspace.join("webxui").join("current.json").is_file());
    assert!(workspace.join(".workbench").join("project.json").is_file());
    assert!(!workspace.join("webxui").join("pages").join("home.svelte").exists());
    let meta: Value =
        serde_json::from_slice(&fs::read(workspace.join(".workbench/project.json")).unwrap()).unwrap();
    assert_eq!(meta["default_page_migrated"], json!(true));
    assert!(workspace
        .join(".scratch")
        .join("demo-app")
        .join("artifacts")
        .is_dir());
    assert!(created["revision"]["seq"].as_u64().unwrap_or(0) >= 1);

    let again = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": workspace.to_string_lossy(),
            "title": "Demo App",
            "kind": "complex"
        }),
    );
    assert_eq!(again["created"], json!(false));

    let got = call_ok(&wb, &host, "wb_project_get", json!({"project_id": "p1"}));
    assert_eq!(got["project"]["workspace"], json!(workspace.to_string_lossy()));
    let list = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(list["total"], json!(1));
}

#[test]
fn create_project_without_workspace_uses_configured_default_workspace() {
    let paths = paths();
    let mut wb = workbench(&paths);
    let config = temp_dir("default-workspace-config");
    let root = temp_dir("default-workspace-root").join("projects");
    let config_file = config.join("config.json");
    fs::write(
        &config_file,
        serde_json::to_vec(&json!({
            "workbench": { "default_workspace": root.to_string_lossy() }
        }))
        .unwrap(),
    )
    .unwrap();
    wb.set_config_path(Some(config_file));
    let host = FakeHost::default();

    for (id, kind, title) in [
        ("p-complex", "complex", "Complex App"),
        ("p-simple", "simple", "Simple App"),
    ] {
        let created = call_ok(
            &wb,
            &host,
            "wb_project_create",
            json!({ "project_id": id, "title": title, "kind": kind }),
        );
        let expected = store::default_workspace_under(&root, title);
        assert_eq!(created["created"], json!(true));
        assert_eq!(created["project"]["kind"], json!(kind));
        assert_eq!(
            created["project"]["workspace"],
            json!(expected.to_string_lossy())
        );
        assert!(expected.is_dir(), "{}", expected.display());
    }
    let complex = store::default_workspace_under(&root, "Complex App");
    assert!(complex.join(".workbench").join("project.json").is_file());
    let simple = store::default_workspace_under(&root, "Simple App");
    assert!(simple
        .join("webxui")
        .join("pages")
        .join("home.svelte")
        .is_file());
}

#[test]
fn explicit_workspace_takes_precedence_over_configured_default() {
    let paths = paths();
    let mut wb = workbench(&paths);
    let config = temp_dir("default-workspace-config");
    let root = temp_dir("default-workspace-root");
    let explicit = temp_dir("explicit-workspace");
    let config_file = config.join("config.json");
    fs::write(
        &config_file,
        serde_json::to_vec(&json!({
            "workbench": { "default_workspace": root.to_string_lossy() }
        }))
        .unwrap(),
    )
    .unwrap();
    wb.set_config_path(Some(config_file));
    let host = FakeHost::default();

    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": explicit.to_string_lossy(),
            "title": "Explicit App",
            "kind": "complex"
        }),
    );
    assert_eq!(
        created["project"]["workspace"],
        json!(explicit.to_string_lossy())
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn create_complex_project_without_workspace_requires_default_when_unconfigured() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let error = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({ "project_id": "p1", "title": "Demo App", "kind": "complex" }),
    );
    assert!(error.contains("复杂项目需要 workspace"), "{error}");
    assert!(error.contains("workbench.default_workspace"), "{error}");
}

#[test]
fn create_project_reports_bad_default_workspace_config_but_explicit_workspace_still_works() {
    let paths = paths();
    let mut wb = workbench(&paths);
    let config = temp_dir("default-workspace-config");
    let config_file = config.join("config.json");
    wb.set_config_path(Some(config_file.clone()));
    let host = FakeHost::default();

    fs::write(
        &config_file,
        r#"{"workbench":{"default_workspace":"relative/projects"}}"#,
    )
    .unwrap();
    let relative = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({ "project_id": "p1", "title": "Demo App", "kind": "simple" }),
    );
    assert!(
        relative.contains("workbench.default_workspace 必须是绝对路径"),
        "{relative}"
    );

    fs::write(&config_file, "not json").unwrap();
    let broken = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({ "project_id": "p1", "title": "Demo App", "kind": "simple" }),
    );
    assert!(broken.contains("配置"), "{broken}");

    let explicit = temp_dir("explicit-workspace");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": explicit.to_string_lossy(),
            "title": "Demo App",
            "kind": "complex"
        }),
    );
    assert_eq!(
        created["project"]["workspace"],
        json!(explicit.to_string_lossy())
    );
}

#[test]
fn delete_complex_project_removes_matching_agent_project_registration() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let other = temp_dir("other-agent-project");
    *agent.agent_projects.lock().unwrap() = vec![
        json!({
            "name": "demo-project",
            "path": workspace.to_string_lossy(),
            "session_count": 2,
        }),
        json!({
            "name": "other-project",
            "path": other.to_string_lossy(),
            "session_count": 0,
        }),
    ];

    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(deleted["deleted"], json!(true));
    assert_eq!(deleted["workspace_kept"], json!(true));
    assert_eq!(deleted["agent_cleanup"]["matched"], json!(1));
    assert_eq!(deleted["agent_cleanup"]["removed"], json!(["demo-project"]));
    assert_eq!(deleted["agent_cleanup"]["errors"], json!([]));
    assert_eq!(deleted["agent_cleanup"]["sessions_matched"], json!(0));
    assert_eq!(deleted["agent_cleanup"]["sessions_deleted"], json!([]));
    assert_eq!(deleted["agent_cleanup"]["sessions_failed"], json!([]));
    assert_eq!(
        deleted["agent_cleanup"]["sessions_skipped_running"],
        json!([])
    );
    assert!(deleted["agent_cleanup"].get("sessions_kept").is_none());
    let calls = agent.calls_named("project_delete");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1["name"], json!("demo-project"));
    assert_eq!(calls[0].1["delete_scratch"], json!(false));
    assert!(workspace.is_dir(), "workspace files are kept");
    assert!(workspace.join(".workbench").join("project.json").is_file());
    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(listed["total"], json!(0));
}

#[test]
fn delete_complex_project_reports_agent_cleanup_failure_without_blocking() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    *agent.agent_projects.lock().unwrap() = vec![json!({
        "name": "demo-project",
        "path": workspace.to_string_lossy(),
        "session_count": 0,
    })];
    *agent.project_delete_error.lock().unwrap() = Some("agent busy".to_string());

    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(deleted["deleted"], json!(true));
    assert_eq!(deleted["agent_cleanup"]["matched"], json!(1));
    assert_eq!(deleted["agent_cleanup"]["removed"], json!([]));
    assert_eq!(
        deleted["agent_cleanup"]["errors"].as_array().map(Vec::len),
        Some(1)
    );
    assert!(deleted["agent_cleanup"]["errors"][0]
        .as_str()
        .unwrap()
        .contains("agent busy"));
    assert!(deleted["note"].as_str().unwrap().contains("未完全成功"));
    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(listed["total"], json!(0));
}

#[test]
fn delete_complex_project_succeeds_when_agent_is_unavailable() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(deleted["deleted"], json!(true));
    assert_eq!(deleted["agent_cleanup"]["matched"], json!(0));
    let errors = deleted["agent_cleanup"]["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    assert!(errors
        .iter()
        .any(|error| error.as_str().unwrap().contains("读取 Agent 会话失败")));
    assert!(errors
        .iter()
        .any(|error| error.as_str().unwrap().contains("读取 Agent 项目失败")));
    assert!(workspace.is_dir());
}

#[test]
fn delete_complex_project_deletes_matching_agent_sessions_in_order() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let worktree = workspace.join(".worktrees").join("ticket-1");
    let nested = workspace.join("nested");
    fs::create_dir_all(&worktree).unwrap();
    fs::create_dir_all(&nested).unwrap();
    let other = temp_dir("other-agent-workspace");
    *agent.agent_projects.lock().unwrap() = vec![json!({
        "name": "demo-project",
        "path": workspace.to_string_lossy(),
        "session_count": 3,
    })];
    *agent.agent_sessions.lock().unwrap() = vec![
        json!({
            "id": "s-active",
            "title": "Active",
            "workspace": format!("\\\\?\\{}", workspace.to_string_lossy()),
            "active": true,
            "running": false,
            "running_subagents": 0,
        }),
        json!({
            "id": "s-root",
            "title": "Root",
            "workspace": workspace.to_string_lossy(),
            "active": false,
            "running": false,
            "running_subagents": 0,
        }),
        json!({
            "id": "s-worktree",
            "title": "Worktree",
            "workspace": worktree.to_string_lossy(),
            "active": false,
            "running": false,
            "running_subagents": 0,
        }),
        json!({
            "id": "s-other",
            "title": "Other",
            "workspace": other.to_string_lossy(),
            "active": false,
            "running": false,
            "running_subagents": 0,
        }),
        json!({
            "id": "s-nested",
            "title": "Nested",
            "workspace": nested.to_string_lossy(),
            "active": false,
            "running": false,
            "running_subagents": 0,
        }),
    ];

    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    let cleanup = &deleted["agent_cleanup"];
    assert_eq!(cleanup["sessions_matched"], json!(3));
    assert_eq!(
        cleanup["sessions_deleted"],
        json!(["s-root", "s-worktree", "s-active"])
    );
    assert_eq!(cleanup["sessions_failed"], json!([]));
    assert_eq!(cleanup["sessions_skipped_running"], json!([]));
    assert_eq!(cleanup["errors"], json!([]));
    assert_eq!(cleanup["removed"], json!(["demo-project"]));
    assert_eq!(cleanup["matched"], json!(1));
    let mutations: Vec<(String, String)> = agent
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(name, arguments)| match name.as_str() {
            "session_delete" => Some((
                "session".to_string(),
                arguments["session_id"].as_str().unwrap_or("").to_string(),
            )),
            "project_delete" => Some((
                "project".to_string(),
                arguments["name"].as_str().unwrap_or("").to_string(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        mutations,
        vec![
            ("session".to_string(), "s-root".to_string()),
            ("session".to_string(), "s-worktree".to_string()),
            ("project".to_string(), "demo-project".to_string()),
            ("session".to_string(), "s-active".to_string()),
        ]
    );
    assert!(workspace.is_dir(), "workspace files are kept");
    assert!(workspace.join(".workbench").join("project.json").is_file());
}

#[test]
fn delete_complex_project_reports_agent_session_cleanup_failure() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    *agent.agent_sessions.lock().unwrap() = vec![json!({
        "id": "s-fail",
        "title": "Fail",
        "workspace": workspace.to_string_lossy(),
        "active": false,
        "running": false,
        "running_subagents": 0,
    })];
    *agent.session_delete_error.lock().unwrap() = Some("session busy".to_string());

    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    let cleanup = &deleted["agent_cleanup"];
    assert_eq!(deleted["deleted"], json!(true));
    assert_eq!(cleanup["sessions_matched"], json!(1));
    assert_eq!(cleanup["sessions_deleted"], json!([]));
    assert_eq!(cleanup["sessions_failed"], json!(["s-fail"]));
    assert_eq!(cleanup["sessions_skipped_running"], json!([]));
    assert_eq!(
        cleanup["errors"].as_array().map(Vec::len),
        Some(1)
    );
    assert!(cleanup["errors"][0]
        .as_str()
        .unwrap()
        .contains("session busy"));
    assert!(deleted["note"].as_str().unwrap().contains("未完全成功"));
}

#[test]
fn delete_complex_project_blocked_by_running_agent_session() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let worktree = workspace.join(".worktrees").join("ticket-1");
    fs::create_dir_all(&worktree).unwrap();
    *agent.agent_sessions.lock().unwrap() = vec![json!({
        "id": "s-running",
        "title": "Running",
        "workspace": workspace.to_string_lossy(),
        "active": false,
        "running": true,
        "running_subagents": 0,
    })];
    let error = call_err(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert!(error.contains("Agent 会话仍在运行"), "{error}");
    assert!(error.contains("s-running"), "{error}");

    *agent.agent_sessions.lock().unwrap() = vec![json!({
        "id": "s-subagent",
        "title": "Subagent",
        "workspace": worktree.to_string_lossy(),
        "active": false,
        "running": false,
        "running_subagents": 2,
    })];
    let error = call_err(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert!(error.contains("Agent 会话仍在运行"), "{error}");
    assert!(error.contains("s-subagent"), "{error}");

    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(listed["total"], json!(1));
    assert!(agent.calls_named("session_delete").is_empty());
    assert!(agent.calls_named("project_delete").is_empty());
}

#[test]
fn delete_complex_project_blocked_when_flow_runs_remain() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-active",
        "flow": "webxui.workbench.delivery",
        "status": "parked",
    }));
    host.run_views.lock().unwrap().insert(
        "run-active".to_string(),
        json!({
            "run_id": "run-active",
            "flow": "webxui.workbench.delivery",
            "status": "parked",
            "input": { "project_id": "p1" },
        }),
    );

    let error = call_err(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert!(error.contains("flow run"), "{error}");
    assert!(error.contains("run-active"), "{error}");
    *host.runs.lock().unwrap() = vec![json!({
        "run_id": "run-active",
        "flow": "webxui.workbench.delivery",
        "status": "succeeded",
    })];
    host.run_views.lock().unwrap().insert(
        "run-active".to_string(),
        json!({
            "run_id": "run-active",
            "flow": "webxui.workbench.delivery",
            "status": "succeeded",
            "input": { "project_id": "p1" },
        }),
    );
    let terminal = call_err(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert!(terminal.contains("flow run"), "{terminal}");
    assert!(terminal.contains("run-active"), "{terminal}");
    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(listed["total"], json!(1));
    assert!(agent.calls_named("session_delete").is_empty());
    assert!(agent.calls_named("project_delete").is_empty());
}

#[test]
fn delete_simple_project_does_not_clean_agent_projects() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "simple");
    *agent.agent_projects.lock().unwrap() = vec![json!({
        "name": "simple-agent-project",
        "path": workspace.to_string_lossy(),
        "session_count": 0,
    })];

    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(deleted["deleted"], json!(true));
    assert!(deleted.get("agent_cleanup").is_none());
    assert!(agent.calls_named("projects_list").is_empty());
    assert!(agent.calls_named("project_delete").is_empty());
}

#[test]
fn flow_request_scope_lists_project_runs_across_delivery_and_bugfix() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    host.runs.lock().unwrap().extend([
        json!({"run_id":"run-delivery-p1","flow":"webxui.workbench.delivery","status":"parked"}),
        json!({"run_id":"run-delivery-p2","flow":"webxui.workbench.delivery","status":"succeeded"}),
        json!({"run_id":"run-bugfix-p1","flow":"webxui.workbench.bugfix","status":"cancelled"}),
        json!({"run_id":"run-bugfix-p2","flow":"webxui.workbench.bugfix","status":"cancelled"}),
    ]);
    for (id, flow, project) in [
        ("run-delivery-p1", "webxui.workbench.delivery", "p1"),
        ("run-delivery-p2", "webxui.workbench.delivery", "p2"),
        ("run-bugfix-p1", "webxui.workbench.bugfix", "p1"),
        ("run-bugfix-p2", "webxui.workbench.bugfix", "p2"),
    ] {
        host.run_views.lock().unwrap().insert(
            id.to_string(),
            json!({
                "run_id": id,
                "flow": flow,
                "status": "parked",
                "input": { "project_id": project },
            }),
        );
    }
    let scope = call_ok(
        &wb,
        &host,
        "wb_flow_request_scope",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(
        scope["run_ids"],
        json!(["run-delivery-p1", "run-bugfix-p1"])
    );
    let error = call_err(
        &wb,
        &host,
        "wb_flow_request_scope",
        json!({ "project_id": "missing" }),
    );
    assert!(error.contains("项目不存在"), "{error}");
}

#[test]
fn default_workspace_directory_uses_project_name_without_hash() {
    let paths = paths();
    let mut wb = workbench(&paths);
    let config = temp_dir("default-workspace-config");
    let root = temp_dir("default-workspace-root").join("projects");
    let config_file = config.join("config.json");
    fs::write(
        &config_file,
        serde_json::to_vec(&json!({
            "workbench": { "default_workspace": root.to_string_lossy() }
        }))
        .unwrap(),
    )
    .unwrap();
    wb.set_config_path(Some(config_file));
    let host = FakeHost::default();

    let first = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({ "title": "PdfCraft", "kind": "complex" }),
    );
    let expected = root.join("pdfcraft");
    assert_eq!(first["created"], json!(true));
    assert_eq!(
        first["project"]["workspace"],
        json!(expected.to_string_lossy())
    );
    assert!(expected.join(".workbench").join("project.json").is_file());
    let duplicate = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({ "title": "PdfCraft", "kind": "complex" }),
    );
    assert!(duplicate.contains("默认工作区目录已存在"), "{duplicate}");

    let chinese = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({ "title": "我的项目", "kind": "simple" }),
    );
    let expected_chinese = root.join("我的项目");
    assert_eq!(
        chinese["project"]["workspace"],
        json!(expected_chinese.to_string_lossy())
    );
    assert!(expected_chinese
        .join("webxui")
        .join("pages")
        .join("home.svelte")
        .is_file());
}

#[test]
fn default_workspace_rejects_existing_directory_without_silent_suffix() {
    let paths = paths();
    let mut wb = workbench(&paths);
    let config = temp_dir("default-workspace-config");
    let root = temp_dir("default-workspace-root");
    let config_file = config.join("config.json");
    fs::write(
        &config_file,
        serde_json::to_vec(&json!({
            "workbench": { "default_workspace": root.to_string_lossy() }
        }))
        .unwrap(),
    )
    .unwrap();
    wb.set_config_path(Some(config_file));
    fs::create_dir_all(root.join("taken")).unwrap();
    let host = FakeHost::default();
    let error = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({ "title": "Taken", "kind": "complex" }),
    );
    assert!(error.contains("默认工作区目录已存在"), "{error}");
    assert!(error.contains("taken"), "{error}");
    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(listed["total"], json!(0));
}

#[test]
fn startup_migration_removes_untouched_default_page_from_complex_project() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let home = workspace.join("webxui").join("pages").join("home.svelte");
    fs::write(&home, crate::standard_project::default_home_page_source()).unwrap();
    clear_default_page_migration_marker(&workspace);

    assert_eq!(store::migrate_complex_default_pages(&paths).unwrap(), 1);
    assert!(!home.exists());
    let meta: Value =
        serde_json::from_slice(&fs::read(workspace.join(".workbench/project.json")).unwrap()).unwrap();
    assert_eq!(meta["default_page_migrated"], json!(true));
    assert_eq!(store::migrate_complex_default_pages(&paths).unwrap(), 0);
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn startup_migration_keeps_user_modified_home_and_marks_once() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let home = workspace.join("webxui").join("pages").join("home.svelte");
    let edited = "<main data-wx-id=\"root\">我的首页</main>\n";
    fs::write(&home, edited).unwrap();
    clear_default_page_migration_marker(&workspace);

    assert_eq!(store::migrate_complex_default_pages(&paths).unwrap(), 0);
    assert_eq!(fs::read_to_string(&home).unwrap(), edited);
    let meta: Value =
        serde_json::from_slice(&fs::read(workspace.join(".workbench/project.json")).unwrap()).unwrap();
    assert_eq!(meta["default_page_migrated"], json!(true));

    // 迁移标记写入后，用户之后手工创建的模板页也不会被再次清理。
    fs::write(&home, crate::standard_project::default_home_page_source()).unwrap();
    assert_eq!(store::migrate_complex_default_pages(&paths).unwrap(), 0);
    assert!(home.is_file());
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn startup_migration_keeps_page_inherited_from_simple_project() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "simple");
    let home = workspace.join("webxui").join("pages").join("home.svelte");
    assert!(home.is_file());
    let upgraded = call_ok(
        &wb,
        &host,
        "wb_project_upgrade",
        json!({"project_id": "p1"}),
    );
    assert_eq!(upgraded["upgraded"], json!(true));
    clear_default_page_migration_marker(&workspace);

    assert_eq!(store::migrate_complex_default_pages(&paths).unwrap(), 0);
    assert!(home.is_file());
    let meta: Value =
        serde_json::from_slice(&fs::read(workspace.join(".workbench/project.json")).unwrap()).unwrap();
    assert!(meta.get("upgraded_at_ms").is_some());
    assert_eq!(meta["default_page_migrated"], json!(true));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}



#[test]
fn work_item_get_reads_full_body_from_tracker_detail() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A", "todo", &[], None)],
    ));
    tracker.set_detail_body("demo-app", "1", "完整 ticket 正文");
    tracker.set_detail_comments(
        "demo-app",
        "1",
        json!([
            {"author": "workbench", "atMs": 1798374000000u64, "body": "workbench failure: failed"},
            {"author": "deck", "atMs": 1798374001000u64, "body": "verified"},
            {"author": "deck", "body": "旧评论"}
        ]),
    );
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    assert_eq!(listed["tickets"][0]["description"], json!("A 说明"));
    let detail = call_ok(
        &wb,
        &host,
        "wb_work_item_get",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert_eq!(detail["ticket"]["title"], json!("A"));
    assert_eq!(detail["ticket"]["description"], json!("完整 ticket 正文"));
    assert_eq!(detail["ticket"]["body"], json!("完整 ticket 正文"));
    assert_eq!(detail["ticket"]["comment_count"], json!(3));
    assert_eq!(detail["ticket"]["comment_items"][0]["atMs"], json!(1798374000000u64));
    assert_eq!(detail["ticket"]["comment_items"][1]["body"], json!("verified"));
    assert!(detail["ticket"]["comment_items"][2].get("atMs").is_none());
    let missing = call_err(
        &wb,
        &host,
        "wb_work_item_get",
        json!({"project_id": "p1", "ticket_id": "999", "effort": "demo-app"}),
    );
    assert!(missing.contains("找不到票据"), "{missing}");
}

#[test]
fn tickets_list_sorts_numeric_ticket_ids_ascending_within_effort() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (10, "J 收尾", "todo", &[], None),
            (2, "B 基础", "todo", &[], None),
            (1, "A 入口", "todo", &[], None),
            (3, "C 扩展", "todo", &[], None),
        ],
    ));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let ids: Vec<&str> = listed["tickets"]
        .as_array()
        .expect("tickets")
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(ids, ["1", "2", "3", "10"], "{listed}");
}

#[test]
fn ticket_id_comparator_keeps_numeric_order_and_stable_text_fallback() {
    use std::cmp::Ordering;

    assert_eq!(super::tracker::compare_ticket_ids("2", "10"), Ordering::Less);
    assert_eq!(super::tracker::compare_ticket_ids("10", "2"), Ordering::Greater);
    assert_eq!(super::tracker::compare_ticket_ids("2", "2"), Ordering::Equal);
    assert_eq!(super::tracker::compare_ticket_ids("01", "1"), Ordering::Less);
    assert_eq!(super::tracker::compare_ticket_ids("a", "b"), Ordering::Less);
    assert_eq!(super::tracker::compare_ticket_ids("b", "a"), Ordering::Greater);
    assert_eq!(
        super::tracker::compare_ticket_ids("2", "a"),
        Ordering::Less,
        "mixed numeric/text ids fall back to the original string, not type buckets"
    );
    assert_eq!(
        super::tracker::compare_ticket_ids("a", "10"),
        Ordering::Greater
    );
}



#[test]
fn project_resources_reads_pages_tables_and_backend_flows() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let pages_dir = workspace.join("webxui").join("pages");
    fs::create_dir_all(&pages_dir).unwrap();
    fs::write(pages_dir.join("home.svelte"), "<main data-wx-id=\"root\">首页</main>\n").unwrap();
    let meta_dir = workspace.join(".webxui");
    fs::create_dir_all(&meta_dir).unwrap();
    fs::write(
        meta_dir.join("project.json"),
        serde_json::to_vec_pretty(&json!({"format": "webxui-project/1", "tables": [{"tableId": "todos", "key": "todos", "name": "待办"}]})).unwrap(),
    )
    .unwrap();
    let flows = workspace.join("package").join("flows");
    fs::create_dir_all(&flows).unwrap();
    fs::write(flows.join("todo.json"), r#"{"id":"todo.flow","name":"待办流程"}"#).unwrap();

    let listed = call_ok(
        &wb,
        &host,
        "wb_project_resources",
        json!({"project_id": "p1"}),
    );
    assert_eq!(listed["pages"][0]["name"], json!("home"));
    assert_eq!(listed["pages"][0]["title"], json!("home"));
    assert_eq!(listed["tables"][0]["tableId"], json!("todos"));
    assert_eq!(listed["backend"]["flows"][0]["id"], json!("todo.flow"));
    assert_eq!(listed["backend"]["flows"][0]["name"], json!("待办流程"));
}


#[test]
fn prototype_page_save_accepts_blank_source_with_default_page() {
    let paths = paths();
    let wb = workbench_with_tracker(&paths, Arc::new(FakeTracker::default()));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "原型页面归属测试"}),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let saved = call_ok(
        &wb,
        &host,
        "wb_prototype_page_save",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_id,
            "page": {"name": "tt", "title": "dd", "source": ""}
        }),
    );
    assert_eq!(saved["ok"], json!(true));
    let source = fs::read_to_string(workspace.join("webxui").join("pages").join("tt.svelte"))
        .expect("default page source");
    assert!(source.contains("data-wx-id=\"root\""), "{source}");
    assert!(source.contains("\"title\": \"dd\""), "{source}");
}

#[test]
fn deleting_requirement_can_close_open_tickets_when_confirmed() {
    let paths = paths();
    let tracker = FakeTracker::seeded(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "有未完成票的需求"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort = super::requirements::assign_effort(&paths, &project, &req_id)
        .expect("assign effort");
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[(1, "实施票一", "todo", &[], None), (2, "实施票二", "todo", &[], None)],
    ));
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-cancelled",
        "status": "cancelled",
        "started_at": "2026-01-01T00:00:00Z",
    }));
    host.run_views.lock().unwrap().insert(
        "run-cancelled".to_string(),
        json!({
            "run_id": "run-cancelled",
            "status": "cancelled",
            "started_at": "2026-01-01T00:00:00Z",
            "finished_at": "2026-01-01T00:00:01Z",
            "input": {
                "project_id": "p1",
                "requirement_id": req_id,
                "effort": effort,
                "start_stage": "requirement"
            },
            "error": {"detail": "用户在工作台取消"}
        }),
    );
    let blocked = call_err(
        &wb,
        &host,
        "wb_requirements_delete",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert!(blocked.contains("未完成实施票"), "{blocked}");
    let deleted = call_ok(
        &wb,
        &host,
        "wb_requirements_delete",
        json!({"project_id": "p1", "requirement_id": req_id, "close_tickets": true}),
    );
    assert_eq!(deleted["deleted"], json!(req_id));
    assert_eq!(deleted["closed_tickets"].as_array().map(Vec::len), Some(2));
    assert_eq!(tracker.ticket_status(&effort, 1), "resolved");
    assert_eq!(tracker.ticket_status(&effort, 2), "resolved");
    assert!(tracker
        .comments()
        .iter()
        .any(|(key, comment)| key == "1" && comment.contains("需求已删除")));
    let remaining = call_ok(
        &wb,
        &host,
        "wb_requirements_list",
        json!({"project_id": "p1"}),
    );
    assert!(remaining["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["id"] != json!(req_id)));
}








#[test]
fn prototype_pages_list_uses_svelte_sources_and_source_baseline() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    fs::write(
        workspace.join("webxui").join("pages").join("home.svelte"),
        "<main data-wx-id=\"home-main\">首页</main>\n",
    )
    .unwrap();
    fs::write(
        workspace.join("webxui").join("pages").join("menu.svelte"),
        "<main data-wx-id=\"menu-main\">菜单</main>\n",
    )
    .unwrap();
    let listed = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    let pages = listed["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["name"], json!("home"));
    assert_eq!(pages[0]["route"], json!("#/home"));
    assert_eq!(pages[1]["name"], json!("menu"));
    assert_eq!(pages[0]["requirement_id"], Value::Null);
    assert!(listed["pageSourceHash"].as_str().is_some());
    assert!(listed.get("confirmed").is_none());
    let hash = listed["pageSourceHash"].clone();

    fs::write(
        workspace.join("webxui").join("pages").join("menu.svelte"),
        "<main data-wx-id=\"menu-main\">菜单 v2</main>\n",
    )
    .unwrap();
    let updated = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    assert_ne!(updated["pageSourceHash"], hash);
    assert_eq!(updated["pages"][1]["source"], json!("<main data-wx-id=\"menu-main\">菜单 v2</main>\n"));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}


#[test]
fn active_prototype_requirement_claims_new_unowned_pages() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "原型 A"}),
    );
    let second = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "需求 B"}),
    );
    let requirement_a = first["requirement"]["id"]
        .as_str()
        .expect("requirement A")
        .to_string();
    let _requirement_b = second["requirement"]["id"]
        .as_str()
        .expect("requirement B")
        .to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort_a = super::requirements::assign_effort(&paths, &project, &requirement_a)
        .expect("effort A");
    let _ = super::requirements::assign_effort(&paths, &project, &_requirement_b);
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-a",
        "status": "parked"
    }));
    host.run_views.lock().unwrap().insert(
        "run-a".to_string(),
        json!({
            "run_id": "run-a",
            "status": "parked",
            "parked_node": "proto",
            "input": {"project_id": "p1", "requirement_id": requirement_a, "effort": effort_a},
            "nodes": {
                "route": {"state": "succeeded", "output": {"next": "prototype"}},
                "proto": {"state": "started"}
            }
        }),
    );
    // 原型代理通过 svelte_file_write 写新页面，不经过原型页面保存能力。
    fs::write(
        workspace.join("webxui").join("pages").join("agent-made.svelte"),
        "<main data-wx-id=\"root\">agent made</main>",
    )
    .unwrap();
    let listed = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    let page = listed["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|page| page["name"] == json!("agent-made"))
        .expect("agent page");
    assert_eq!(page["requirement_id"], json!(requirement_a), "{listed}");
    assert_eq!(page["effort"], json!(effort_a), "{listed}");

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}



#[test]
fn svelte_build_uses_selected_worktree_workspace() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let worktree = workspace.join(".worktrees").join("todo-req-0001-test");
    fs::create_dir_all(&worktree).unwrap();
    let missing = crate::svelte_pages::build(
        &json!({
            "project_id": "p1",
            "workspace": worktree.to_string_lossy(),
        }),
        &paths,
    )
    .expect_err("empty worktree must not fall back to the scaffolded main workspace");
    assert!(missing.contains("不是标准 Vite 工程"), "{missing}");
    assert!(
        missing.contains(&worktree.join("webxui").join("package.json").to_string_lossy().to_string()),
        "{missing}"
    );

    let outside = temp_dir("svelte-build-outside");
    let rejected = crate::svelte_pages::build(
        &json!({
            "project_id": "p1",
            "workspace": outside.to_string_lossy(),
        }),
        &paths,
    )
    .expect_err("workspace outside the project must be rejected");
    assert!(rejected.contains("项目工作区内"), "{rejected}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&outside);
    let _ = fs::remove_dir_all(&paths.data);
}


#[test]
fn release_prepare_lists_open_completed_and_attach_records_completed_tickets() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("规格"),
        &[
            (1, "已完成票", "done", &[], None),
            (2, "未完成票", "todo", &[], None),
        ],
    ));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let prepared = call_ok(
        &wb,
        &host,
        "wb_release_prepare",
        json!({"project_id": "p1"}),
    );
    assert_eq!(prepared["open_count"], json!(1));
    assert_eq!(prepared["completed_count"], json!(1));
    assert_eq!(prepared["open_tickets"][0]["title"], json!("未完成票"));
    assert!(prepared["platforms"].as_array().unwrap().contains(&json!("x86_64-pc-windows-msvc")));
    assert_eq!(prepared["packaging"], json!("standard"));
    let flows = workspace.join("package").join("flows");
    fs::create_dir_all(&flows).unwrap();
    fs::write(flows.join("demo-app.flow.json"), r#"{"id":"demo-app.flow","version":"1.0.0"}"#).unwrap();
    let composite = call_ok(
        &wb,
        &host,
        "wb_release_prepare",
        json!({"project_id": "p1"}),
    );
    assert_eq!(composite["packaging"], json!("standard"));
    assert_eq!(composite["flow_dependencies"], json!([]));

    let releases = workspace.join("releases");
    fs::create_dir_all(&releases).unwrap();
    let release_path = releases.join("1.0.0.json");
    fs::write(&release_path, r#"{"version":"1.0.0","publishedAtMs":1}"#).unwrap();
    let attached =
        super::release::attach_completed_tickets(&wb, &workspace, &release_path).expect("attach");
    assert_eq!(attached.as_array().unwrap().len(), 1);
    let saved: Value = serde_json::from_slice(&fs::read(&release_path).unwrap()).unwrap();
    assert_eq!(saved["completedTickets"][0]["title"], json!("已完成票"));
    assert_eq!(saved["openTicketCount"], json!(1));
}

#[test]
fn requirement_and_issue_attachments_are_stored_and_viewable() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "title": "带附件需求", "body": "需求正文"}),
    );
    let req_id = requirement["requirement"]["id"].as_str().unwrap().to_string();
    let source = temp_dir("attachment-source");
    let image = source.join("shot.png");
    fs::write(&image, b"png-bytes").unwrap();
    let blob = json!({
        "$blob": format!("sha256:{}", "b".repeat(64)),
        "path": image.to_string_lossy(),
        "size": 9,
    });
    let attached = call_ok(
        &wb,
        &host,
        "wb_requirements_attach",
        json!({
            "project_id": "p1",
            "requirement_id": req_id,
            "name": "shot.png",
            "mime": "image/png",
            "blob": blob,
        }),
    );
    let req_path = attached["attachment"]["path"].as_str().unwrap().to_string();
    assert!(req_path.starts_with(".scratch/demo-app/attachments/requirement/"));
    assert!(workspace.join(&req_path).is_file());
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    assert_eq!(listed["requirements"][0]["attachments"][0]["name"], json!("shot.png"));
    let (view_path, mime, _) = super::attachments::view_file(
        &paths,
        &json!({"project_id": "p1", "path": req_path}),
    )
    .expect("view requirement attachment");
    assert!(view_path.is_file());
    assert_eq!(mime, "image/png");
    let stale = call_err(
        &wb,
        &host,
        "wb_requirements_attachment_remove",
        json!({
            "project_id": "p1",
            "requirement_id": req_id,
            "index": 0,
            "path": ".scratch/demo-app/attachments/requirement/other.png",
        }),
    );
    assert!(stale.contains("附件列表已变化"), "{stale}");
    let removed = call_ok(
        &wb,
        &host,
        "wb_requirements_attachment_remove",
        json!({
            "project_id": "p1",
            "requirement_id": req_id,
            "index": 0,
            "path": req_path,
        }),
    );
    assert_eq!(removed["attachments"], json!([]));
    assert!(!workspace.join(&req_path).exists(), "orphan requirement attachment removed");
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    assert_eq!(listed["requirements"][0]["attachments"], json!([]));
    let invalid = super::attachments::view_file(
        &paths,
        &json!({"project_id": "p1", "path": "../outside.png"}),
    )
    .expect_err("outside path rejected");
    assert!(invalid.contains("附件目录"), "{invalid}");

    let bug = call_ok(
        &wb,
        &host,
        "wb_work_item_create",
        json!({"project_id": "p1", "kind": "bug", "title": "带图 bug"}),
    );
    let ticket_id = bug["created"]["key"].as_str().unwrap().to_string();
    let attached_bug = call_ok(
        &wb,
        &host,
        "wb_work_item_attach",
        json!({
            "project_id": "p1",
            "ticket_id": ticket_id,
            "effort": "demo-app-unassigned",
            "name": "shot.png",
            "mime": "image/png",
            "blob": blob,
        }),
    );
    assert_eq!(attached_bug["attachments"].as_array().unwrap().len(), 1);
    let tickets = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let bug_row = tickets["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == json!("bug"))
        .expect("bug row");
    assert_eq!(bug_row["attachments"][0]["name"], json!("shot.png"));
    let issue_path = attached_bug["attachment"]["path"].as_str().unwrap();
    assert!(issue_path.starts_with(".scratch/demo-app/attachments/issue/"));
    let (issue_file, issue_mime, _) = super::attachments::view_file(
        &paths,
        &json!({"project_id": "p1", "path": issue_path}),
    )
    .expect("view issue attachment");
    assert!(issue_file.is_file());
    assert_eq!(issue_mime, "image/png");
    let removed_bug = call_ok(
        &wb,
        &host,
        "wb_work_item_attachment_remove",
        json!({
            "project_id": "p1",
            "ticket_id": ticket_id,
            "effort": "demo-app-unassigned",
            "index": 0,
            "path": issue_path,
        }),
    );
    assert_eq!(removed_bug["attachments"], json!([]));
    assert!(!workspace.join(issue_path).exists(), "orphan issue attachment removed");
    let tickets = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let bug_row = tickets["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == json!("bug"))
        .expect("bug row");
    assert_eq!(bug_row["attachments"], json!([]));
}

#[test]
fn complex_project_rename_export_and_delete_keep_workspace() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let renamed = call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "新项目名"}),
    );
    assert_eq!(renamed["project"]["title"], json!("新项目名"));
    let exported = call_ok(
        &wb,
        &host,
        "wb_project_export",
        json!({"project_id": "p1"}),
    );
    assert_eq!(exported["content"]["format"], json!("webxui-svelte-project/1"));
    assert_eq!(exported["filename"], json!("新项目名.wxui"));
    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({"project_id": "p1"}),
    );
    assert_eq!(deleted["deleted"], json!(true));
    assert_eq!(deleted["workspace_kept"], json!(true));
    assert!(workspace.is_dir(), "workspace files are kept");
    let listed = call_ok(&wb, &host, "wb_project_list", json!({}));
    assert_eq!(listed["total"], json!(0));
}




#[test]
fn project_templates_catalog_lists_frontends_backends_and_defaults() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let catalog = call_ok(&wb, &host, "wb_project_templates", json!({}));
    assert_eq!(catalog["defaults"]["frontend"], json!("svelte"));
    assert_eq!(catalog["defaults"]["backend"], json!("rust"));
    assert_eq!(catalog["default_workspace"], json!(""));
    let frontends = catalog["frontends"].as_array().expect("frontends");
    let svelte = frontends
        .iter()
        .find(|row| row["id"] == json!("svelte"))
        .expect("svelte frontend");
    assert_eq!(svelte["label"], json!("Svelte"));
    assert_eq!(svelte["default"], json!(true));
    assert_eq!(svelte["editor"], json!("svelte"));
    assert_eq!(svelte["builtin_components"], json!(true));
    let backends = catalog["backends"].as_array().expect("backends");
    for id in ["rust", "c", "powershell"] {
        assert!(
            backends.iter().any(|row| row["id"] == json!(id)),
            "missing backend {id}"
        );
    }
    let rust = backends
        .iter()
        .find(|row| row["id"] == json!("rust"))
        .expect("rust backend");
    assert_eq!(rust["label"], json!("Rust"));
    assert_eq!(rust["default"], json!(true));
    assert_eq!(rust["bootstrap"], json!(true));
    let c = backends
        .iter()
        .find(|row| row["id"] == json!("c"))
        .expect("c backend");
    assert_eq!(c["default"], json!(false));
    assert_eq!(c["language"], json!("c"));
}

#[test]
fn project_templates_catalog_includes_configured_default_workspace() {
    let paths = paths();
    let mut wb = workbench(&paths);
    let config = temp_dir("template-config");
    let config_file = config.join("config.json");
    wb.set_config_path(Some(config_file.clone()));
    let host = FakeHost::default();

    fs::write(
        &config_file,
        r#"{"workbench":{"default_workspace":"D:\\work\\projects"}}"#,
    )
    .unwrap();
    let catalog = call_ok(&wb, &host, "wb_project_templates", json!({}));
    assert_eq!(catalog["default_workspace"], json!(r"D:\work\projects"));

    fs::write(
        &config_file,
        r#"{"workbench":{"default_workspace":"relative\\projects"}}"#,
    )
    .unwrap();
    let catalog = call_ok(&wb, &host, "wb_project_templates", json!({}));
    assert_eq!(catalog["default_workspace"], json!(""));

    fs::write(&config_file, "not json").unwrap();
    let catalog = call_ok(&wb, &host, "wb_project_templates", json!({}));
    assert_eq!(catalog["default_workspace"], json!(""));
}

#[test]
fn create_project_records_selected_frontend_and_backend_and_marker() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("selected-template");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-template",
            "workspace": workspace.to_string_lossy(),
            "title": "Template App",
            "kind": "complex",
            "frontend": "svelte",
            "backend": "rust"
        }),
    );
    assert_eq!(created["project"]["frontend"], json!("svelte"));
    assert_eq!(created["project"]["backend"], json!("rust"));
    assert!(!workspace.join("webxui/pages/home.svelte").exists());
    assert!(workspace.join("webxui/lib/App.svelte").is_file());
    assert!(workspace.join("src/main.rs").is_file());
    let meta: Value =
        serde_json::from_slice(&fs::read(workspace.join(".workbench/project.json")).unwrap())
            .unwrap();
    assert_eq!(meta["frontend"], json!("svelte"));
    assert_eq!(meta["backend"], json!("rust"));
    let marker: Value = serde_json::from_slice(
        &fs::read(workspace.join(".webxui/template.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(marker["schema"], json!(1));
    assert_eq!(marker["frontend"], json!("svelte"));
    assert_eq!(marker["backend"], json!("rust"));
    let got = call_ok(
        &wb,
        &host,
        "wb_project_get",
        json!({"project_id": "p-template"}),
    );
    assert_eq!(got["project"]["frontend"], json!("svelte"));
    assert_eq!(got["project"]["backend"], json!("rust"));
}

#[test]
fn create_project_uses_c_and_powershell_backends_with_svelte_frontend() {
    for backend in ["c", "powershell"] {
        let paths = paths();
        let wb = workbench(&paths);
        let host = FakeHost::default();
        let workspace = temp_dir(&format!("backend-{backend}"));
        let created = call_ok(
            &wb,
            &host,
            "wb_project_create",
            json!({
                "project_id": format!("p-{backend}"),
                "workspace": workspace.to_string_lossy(),
                "title": format!("Backend {backend}"),
                "kind": "simple",
                "frontend": "svelte",
                "backend": backend
            }),
        );
        assert_eq!(created["project"]["frontend"], json!("svelte"));
        assert_eq!(created["project"]["backend"], json!(backend));
        assert!(workspace.join("webxui/lib/App.svelte").is_file());
        assert!(workspace.join("webxui/pages/home.svelte").is_file());
        assert!(!workspace.join("Cargo.toml").exists());
        if backend == "c" {
            assert!(workspace.join("src/main.c").is_file());
            assert!(workspace.join("src/svcd_plugin.h").is_file());
            assert!(workspace.join("src/webxui_app_runtime.h").is_file());
        } else {
            assert!(workspace.join("src/main.ps1").is_file());
            assert!(workspace.join("package/payload/lib/SvcdPlugin.ps1").is_file());
            assert!(workspace.join("package/payload/lib/WebXuiAppRuntime.ps1").is_file());
            assert!(workspace.join("platforms/unix.json").is_file());
            assert!(workspace.join("platforms/windows.json").is_file());
        }
        let manifest: Value =
            serde_json::from_slice(&fs::read(workspace.join("package/manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["id"], json!(format!("backend-{backend}")));
        assert!(manifest["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cap| cap["name"] == json!("state")));
        let marker: Value = serde_json::from_slice(
            &fs::read(workspace.join(".webxui/template.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(marker["frontend"], json!("svelte"));
        assert_eq!(marker["backend"], json!(backend));
    }
}

#[test]
fn create_project_rejects_unknown_frontend_or_backend() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("unknown-template");
    let frontend_error = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-unknown-frontend",
            "workspace": workspace.to_string_lossy(),
            "title": "Unknown Frontend",
            "kind": "simple",
            "frontend": "does-not-exist"
        }),
    );
    assert!(frontend_error.contains("未知的 WebXUI 前端模板"), "{frontend_error}");
    assert!(frontend_error.contains("svelte"), "{frontend_error}");
    let backend_error = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-unknown-backend",
            "workspace": workspace.to_string_lossy(),
            "title": "Unknown Backend",
            "kind": "simple",
            "backend": "does-not-exist"
        }),
    );
    assert!(backend_error.contains("未知的 WebXUI 后端模板"), "{backend_error}");
    assert!(backend_error.contains("rust"), "{backend_error}");
    assert!(backend_error.contains("powershell"), "{backend_error}");
    assert!(!workspace.join(".webxui/template.json").exists());
}

#[test]
fn headless_project_has_no_webxui_or_components_and_prepare_build_keeps_it_absent() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    for backend in ["rust", "c", "powershell"] {
        let workspace = temp_dir(&format!("headless-no-webxui-{backend}"));
        let created = call_ok(
            &wb,
            &host,
            "wb_project_create",
            json!({
                "project_id": format!("p-headless-{backend}"),
                "workspace": workspace.to_string_lossy(),
                "title": "Headless Clean",
                "kind": "complex",
                "headless": true,
                "frontend": "svelte",
                "backend": backend
            }),
        );
        assert_eq!(created["project"]["frontend"], json!("svelte"));
        assert_eq!(created["project"]["backend"], json!(backend));
        assert_eq!(created["project"]["headless"], json!(true));
        assert!(!workspace.join("webxui").exists(), "{backend}: headless 不应生成 webxui/");
        assert!(!workspace.join("webxui/current.json").exists());
        assert!(workspace.join(".webxui/template.json").is_file());
        let meta: Value =
            serde_json::from_slice(&fs::read(workspace.join(".workbench/project.json")).unwrap())
                .unwrap();
        assert_eq!(meta["frontend"], json!("svelte"));
        assert_eq!(meta["backend"], json!(backend));
        let manifest: Value =
            serde_json::from_slice(&fs::read(workspace.join("package/manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["id"], json!("headless-clean"));
        assert!(manifest.get("ui").is_none(), "{backend}: {manifest}");
        assert_eq!(
            crate::standard_project::ensure_project_components(&workspace, &paths).unwrap(),
            0,
            "{backend}: headless 不安装内置组件库"
        );
        assert!(!workspace.join("webxui").exists());

        let app = json!({
            "id": "headless-clean",
            "name": "Headless Clean",
            "version": "0.1.1",
            "desc": "无页面应用"
        });
        {
            let _guard = crate::standard_project::prepare_build(&workspace, &app).unwrap();
            assert!(!workspace.join("webxui").exists(), "{backend}: prepare_build 不能补回前端");
        }
        assert!(!workspace.join("webxui").exists());
        let build: Value =
            serde_json::from_slice(&fs::read(workspace.join("build.json")).unwrap()).unwrap();
        assert_eq!(build["build"]["command"][1], json!("build.sh"));
    }
}

#[test]
fn legacy_registry_record_defaults_to_svelte_and_rust() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "simple");
    let registry_path = paths.data.join("workbench").join("projects.json");
    let mut registry: Value =
        serde_json::from_slice(&fs::read(&registry_path).unwrap()).unwrap();
    let row = registry["projects"]["p1"].as_object_mut().unwrap();
    row.remove("frontend");
    row.remove("backend");
    fs::write(&registry_path, serde_json::to_vec_pretty(&registry).unwrap()).unwrap();
    let loaded = call_ok(
        &wb,
        &host,
        "wb_project_get",
        json!({"project_id": "p1"}),
    );
    assert_eq!(loaded["project"]["frontend"], json!("svelte"));
    assert_eq!(loaded["project"]["backend"], json!("rust"));
}


#[test]
fn simple_projects_use_standard_svelte_scaffold_and_can_bind_and_delete() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (created, workspace) = create_project(&wb, &host, "simple");
    assert_eq!(created["created"], json!(true));
    assert_eq!(created["project"]["kind"], json!("simple"));
    assert!(workspace.join("webxui").join("package.json").is_file());
    assert!(workspace.join("webxui").join("vite.config.ts").is_file());
    assert!(workspace.join("webxui").join("pages").join("home.svelte").is_file());
    assert!(workspace.join("webxui").join("components").join("Button.svelte").is_file());
    assert!(workspace.join("webxui").join("components").join("Button.component.json").is_file());
    assert!(workspace.join("webxui").join("styles").join("tokens.css").is_file());
    assert!(!workspace.join("webxui").join("current.json").exists());
    assert!(!workspace.join(".workbench").exists());
    assert!(!workspace.join(".scratch").exists());

    let bound = call_ok(&wb, &host, "wb_bind_workspace", json!({ "project_id": "p1" }));
    assert_eq!(bound["project_id"], json!("p1"));
    assert_eq!(bound["workspace"], json!(workspace.to_string_lossy()));

    let deleted = call_ok(&wb, &host, "wb_project_delete", json!({ "project_id": "p1" }));
    assert_eq!(deleted["deleted"], json!(true));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}



#[test]
fn flow_sync_is_idempotent_and_cleanup_deletes_owned_flows() {
    let host = FakeHost::default();
    let definition = json!({
        "ir": "flow/2.0", "id": "demo.flow", "version": "1.0.0",
        "contract": {}, "interface": {},
        "graph": {"nodes": [{"id": "v", "kind": "value", "out": {"ok": true}}], "edges": []}
    });
    let first = flows::register(
        &host,
        &json!({"definitions": [{"id": "demo.flow", "definition": definition}]}),
    )
    .expect("register");
    assert_eq!(first["flows"][0]["action"], json!("upserted"));
    let revision = first["flows"][0]["revision"].clone();
    let second = flows::register(
        &host,
        &json!({"definitions": [{"id": "demo.flow", "definition": definition}]}),
    )
    .expect("idempotent");
    assert_eq!(second["flows"][0]["action"], json!("unchanged"));
    assert_eq!(second["flows"][0]["revision"], revision);
    let put_calls = host
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.starts_with("put:demo.flow"))
        .count();
    assert_eq!(put_calls, 1, "相同定义不重复写入");

    let changed = json!({
        "ir": "flow/2.0", "id": "demo.flow", "version": "1.0.1",
        "contract": {}, "interface": {},
        "graph": {"nodes": [{"id": "v", "kind": "value", "out": {"ok": false}}], "edges": []}
    });
    let third = flows::register(
        &host,
        &json!({"definitions": [{"id": "demo.flow", "definition": changed}]}),
    )
    .expect("upgrade");
    assert_eq!(third["flows"][0]["action"], json!("upserted"));
    assert_ne!(third["flows"][0]["revision"], revision);

    // 目录同步：随包 flow/*.json。
    let dir = temp_root("flows");
    fs::write(
        dir.join("demo.flow.json"),
        serde_json::to_vec(&changed).unwrap(),
    )
    .expect("flow file");
    let synced = flows::sync_directory(&host, &dir).expect("sync directory");
    assert_eq!(synced["total"], json!(1));
    assert_eq!(synced["flows"][0]["action"], json!("unchanged"));

    let cleaned = flows::cleanup(&host, &json!({"ids": ["demo.flow"]})).expect("cleanup");
    assert_eq!(cleaned["total"], json!(1));
    assert!(host.flows.lock().unwrap().is_empty());
}

#[test]
fn background_reindex_is_accepted_idempotent_and_visible() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(&wb, &host, "wb_reindex", json!({"project_id": "p1"}));
    assert_eq!(first["accepted"], json!(true));
    let task_id = first["task_id"].as_str().expect("task id").to_string();
    let mut state = String::new();
    for _ in 0..100 {
        let task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        state = task["task"]["state"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if state == "completed" || state == "failed" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state, "completed");
    assert!(workspace.join(".workbench").join("index.json").is_file());
    let second = call_ok(&wb, &host, "wb_reindex", json!({"project_id": "p1"}));
    assert_eq!(second["task_id"], json!(task_id), "同项目幂等复用任务");
    let list = call_ok(&wb, &host, "wb_tasks_list", json!({}));
    assert!(list["total"].as_u64().unwrap_or(0) >= 1);
    let cancel = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
    assert_eq!(cancel["cancelled"], json!(false), "已完成任务不可取消");
    let missing = call_err(&wb, &host, "wb_tasks_get", json!({"id": "bg-nope"}));
    assert!(missing.contains("不存在"), "{missing}");
}

#[test]
fn publish_task_cancel_is_rejected_while_running() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let task = wb
        .spawn_task("workbench.publish", None, |ctx| {
            let _ = ctx.cancel.sleep(Duration::from_millis(120));
            Ok(json!({"ok": true}))
        })
        .expect("task");
    let cancel = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task.id}));
    assert_eq!(cancel["cancelled"], json!(false), "发布任务不可中途取消");
    assert!(cancel["reason"].as_str().unwrap_or("").contains("发布"));
    let mut state = String::new();
    for _ in 0..100 {
        let view = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task.id}));
        state = view["task"]["state"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if state != "running" {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state, "completed", "被拒绝取消的发布任务应正常完成");
}

#[test]
fn workspace_file_hash_is_stable_and_git_is_best_effort() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    assert!(workspace.join(".git").is_dir(), "complex 项目应初始化 git（本机有 git 时）");
    let record = store::read_revision(&workspace).expect("revision");
    assert!(record["git"].is_string() || record["git"].is_null());
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(Path::new(&workspace))
        .output();
    if let Ok(output) = status {
        assert!(output.status.success() || record["git"].is_null());
    }
}

#[derive(Default)]
struct FakeAgent {
    calls: Mutex<Vec<(String, Value)>>,
    project_open_error: Mutex<Option<String>>,
    managed_policy_error: Mutex<Option<String>>,
    project_open_response: Option<Value>,
    agent_projects: Mutex<Vec<Value>>,
    projects_list_error: Mutex<Option<String>>,
    project_delete_error: Mutex<Option<String>>,
    agent_sessions: Mutex<Vec<Value>>,
    sessions_list_error: Mutex<Option<String>>,
    session_delete_error: Mutex<Option<String>>,
}

impl FakeAgent {
    fn calls_named(&self, capability: &str) -> Vec<(String, Value)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == capability)
            .cloned()
            .collect()
    }
}

impl super::agent_host::AgentHost for FakeAgent {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap()
            .push((capability.to_string(), arguments.clone()));
        match capability {
            "status" => Ok(json!({ "ok": true, "model": "fake-model" })),
            "project_open" => {
                if let Some(error) = self.project_open_error.lock().unwrap().as_ref() {
                    return Err(error.clone());
                }
                Ok(self.project_open_response.clone().unwrap_or_else(|| {
                    json!({
                        "ok": true,
                        "project": { "name": "fake-project" },
                    })
                }))
            }
            "managed_policy_update" => {
                if let Some(error) = self.managed_policy_error.lock().unwrap().as_ref() {
                    return Err(error.clone());
                }
                Ok(json!({"ok": true, "updated_units": 1, "updated_gates": 0}))
            }
            "projects_list" => {
                if let Some(error) = self.projects_list_error.lock().unwrap().as_ref() {
                    return Err(error.clone());
                }
                Ok(json!({
                    "ok": true,
                    "projects": self.agent_projects.lock().unwrap().clone(),
                }))
            }
            "project_delete" => {
                if let Some(error) = self.project_delete_error.lock().unwrap().as_ref() {
                    return Err(error.clone());
                }
                Ok(json!({"ok": true, "deleted": true}))
            }
            "sessions_list" => {
                if let Some(error) = self.sessions_list_error.lock().unwrap().as_ref() {
                    return Err(error.clone());
                }
                Ok(json!({
                    "ok": true,
                    "sessions": self.agent_sessions.lock().unwrap().clone(),
                }))
            }
            "session_delete" => {
                if let Some(error) = self.session_delete_error.lock().unwrap().as_ref() {
                    return Err(error.clone());
                }
                Ok(json!({
                    "ok": true,
                    "deleted": true,
                    "session_id": arguments["session_id"],
                }))
            }
            other => Err(format!("fake agent does not provide {other}")),
        }
    }
}

fn agent_workbench(paths: &Paths, agent: Arc<FakeAgent>) -> Workbench {
    Workbench::with_agent_tracker(paths, agent, Arc::new(FakeTracker::default()))
}
















#[test]
fn flow_run_view_projects_steps_for_running_paused_failed_and_skipped_states() {
    let waiting = super::requirements::flow_run_view(
        &json!({
            "run_id": "run-tickets",
            "status": "parked",
            "parked_node": "tickets",
            "nodes": {
                "agent_prompt": {"state": "succeeded"},
                "delivery_policy": {"state": "succeeded"},
                "require_prompt": {"state": "succeeded"},
                "require": {"state": "succeeded"},
                "require_check": {"state": "succeeded"},
                "route": {"state": "succeeded", "output": {"next": "spec"}},
                "tickets_prompt": {"state": "succeeded"},
                "tickets": {"state": "started"}
            }
        }),
    );
    assert_eq!(waiting["steps"].as_array().map(Vec::len), Some(7));
    assert_eq!(waiting["current_step"], json!("tickets"));
    assert_eq!(waiting["parked_node"], json!("tickets"));
    assert_eq!(waiting["steps"][0]["state"], json!("done"));
    assert_eq!(waiting["steps"][1]["state"], json!("skipped"));
    assert_eq!(waiting["steps"][2]["state"], json!("waiting"));
    assert_eq!(waiting["steps"][3]["state"], json!("pending"));

    let failed = super::requirements::flow_run_view(
        &json!({
            "run_id": "run-fail",
            "status": "failed",
            "nodes": {
                "require": {"state": "succeeded"},
                "require_check": {"state": "succeeded"},
                "route": {"state": "succeeded", "output": {"next": "prototype"}},
                "proto_prompt": {"state": "succeeded"},
                "proto": {"state": "failed"}
            }
        }),
    );
    assert_eq!(failed["current_step"], json!("prototype"));
    assert_eq!(failed["failed_node"], json!("proto"));
    assert_eq!(failed["steps"][0]["state"], json!("done"));
    assert_eq!(failed["steps"][1]["state"], json!("failed"));
    assert_eq!(failed["steps"][2]["state"], json!("pending"));

    let succeeded = super::requirements::flow_run_view(&json!({
        "run_id": "run-done",
        "status": "succeeded",
        "nodes": {
            "route": {"state": "succeeded", "output": {"next": "spec"}},
            "require": {"state": "succeeded"},
            "require_check": {"state": "succeeded"},
            "tickets": {"state": "succeeded"},
            "tickets_check": {"state": "succeeded"},
            "commit": {"state": "succeeded"},
            "dev_worktree": {"state": "succeeded"},
            "dev": {"state": "succeeded"},
            "integrate": {"state": "succeeded"},
            "dev_check": {"state": "succeeded"},
            "quality": {"state": "succeeded"},
            "quality_check": {"state": "succeeded"},
            "build": {"state": "succeeded"},
            "publish": {"state": "succeeded"}
        }
    }));
    assert!(succeeded["current_step"].is_null());
    assert_eq!(succeeded["steps"][1]["state"], json!("skipped"));
    for index in [0, 2, 3, 4, 5, 6] {
        assert_eq!(
            succeeded["steps"][index]["state"],
            json!("done"),
            "step {index}: {succeeded}"
        );
    }
}

#[test]
fn requirement_run_action_calls_host_pause_continue_cancel() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "流程控制"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-act",
        "status": "running",
        "started_at": "2026-01-01T00:00:00Z"
    }));
    host.run_views.lock().unwrap().insert(
        "run-act".to_string(),
        json!({
            "run_id": "run-act",
            "status": "running",
            "started_at": "2026-01-01T00:00:00Z",
            "input": {"project_id": "p1", "requirement_id": req_id}
        }),
    );
    let paused = call_ok(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "pause"}),
    );
    assert_eq!(paused["accepted"], json!(true));
    assert_eq!(paused["run_id"], json!("run-act"));
    assert!(paused.get("result").is_none());
    assert!(host
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "pause_run:run-act"));
    let running_err = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "continue"}),
    );
    assert!(running_err.contains("只有暂停中的流程可以继续"), "{running_err}");
    host.run_views.lock().unwrap().insert(
        "run-act".to_string(),
        json!({
            "run_id": "run-act",
            "status": "paused",
            "pause_reason": "manual",
            "input": {"project_id": "p1", "requirement_id": req_id}
        }),
    );
    let resumed = call_ok(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "continue"}),
    );
    assert_eq!(resumed["action"], json!("continue"));
    assert!(host
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "continue_run:run-act"));
    host.run_views.lock().unwrap().insert(
        "run-act".to_string(),
        json!({
            "run_id": "run-act",
            "status": "paused",
            "pause_reason": "gate",
            "input": {"project_id": "p1", "requirement_id": req_id}
        }),
    );
    let gate_err = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "continue"}),
    );
    assert!(gate_err.contains("手动暂停或日志达到上限"), "{gate_err}");
    let reason_err = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "pause", "reason": "x"}),
    );
    assert!(reason_err.contains("只有取消流程支持 reason"), "{reason_err}");
    let cancelled = call_ok(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "cancel"}),
    );
    assert_eq!(cancelled["action"], json!("cancel"));
    let cancel = host.cancels.lock().unwrap().last().cloned().expect("cancel");
    assert_eq!(cancel["id"], json!("run-act"));
    assert_eq!(cancel["reason"], json!("用户在工作台取消"));
    let err = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "bogus"}),
    );
    assert!(err.contains("不支持的流程操作"), "{err}");
    let unknown = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "pause", "extra": 1}),
    );
    assert!(unknown.contains("unknown argument"), "{unknown}");
    let created2 = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "无流程"}),
    );
    let req2 = created2["requirement"]["id"].as_str().expect("req2");
    let no_run = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req2, "action": "pause"}),
    );
    assert!(no_run.contains("当前没有运行中的流程"), "{no_run}");
}

#[test]
fn requirement_run_action_retries_failed_run_from_its_failed_node() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "失败流程重试"}),
    );
    let req_id = created["requirement"]["id"]
        .as_str()
        .expect("req id")
        .to_string();
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-fail",
        "flow": "webxui.workbench.delivery",
        "status": "failed",
        "started_at": "2026-01-01T00:00:00Z"
    }));
    let failed_view = json!({
        "run_id": "run-fail",
        "status": "failed",
        "started_at": "2026-01-01T00:00:00Z",
        "input": {"project_id": "p1", "requirement_id": req_id},
        "nodes": {
            "require": {"state": "succeeded"},
            "dev_worktree": {"state": "succeeded"},
            "dev": {"state": "succeeded"},
            "dev_check": {"state": "failed"}
        }
    });
    host.run_views
        .lock()
        .unwrap()
        .insert("run-fail".to_string(), failed_view.clone());

    let retried = call_ok(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "retry"}),
    );
    assert_eq!(retried["accepted"], json!(true));
    assert_eq!(retried["action"], json!("retry"));
    assert_eq!(retried["run_id"], json!("run-fail"));
    assert_eq!(retried["node"], json!("dev_check"));
    let retry = host.retries.lock().unwrap().last().cloned().expect("retry");
    assert_eq!(retry["id"], json!("run-fail"));
    assert_eq!(retry["node"], json!("dev_check"));
    assert!(
        host.starts.lock().unwrap().is_empty(),
        "failed run 的继续不得新建 run"
    );

    let mut cancelled_view = failed_view;
    cancelled_view["status"] = json!("cancelled");
    host.run_views
        .lock()
        .unwrap()
        .insert("run-fail".to_string(), cancelled_view);
    let cancelled = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "retry"}),
    );
    assert!(cancelled.contains("只有失败的流程可以重试"), "{cancelled}");
    assert_eq!(host.retries.lock().unwrap().len(), 1);

    host.run_views
        .lock()
        .unwrap()
        .insert(
            "run-fail".to_string(),
            json!({
                "run_id": "run-fail",
                "status": "failed",
                "started_at": "2026-01-01T00:00:00Z",
                "input": {"project_id": "p1", "requirement_id": req_id},
                "nodes": {"unknown_node": {"state": "failed"}}
            }),
        );
    let no_node_err = call_err(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "retry"}),
    );
    assert!(no_node_err.contains("没有可重试的失败节点"), "{no_node_err}");
}

#[test]
fn running_managed_session_projects_recovery_status_and_current_dev_ticket() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(Value::Null);
    let wb = Workbench::with_agent_tracker(&paths, agent.clone(), tracker.clone());
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "恢复状态"}),
    );
    let req_id = created["requirement"]["id"]
        .as_str()
        .expect("req id")
        .to_string();
    let started = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    let effort = started["effort"].as_str().expect("effort").to_string();
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[
            (6, "六", "todo", &[], None),
            (7, "七", "todo", &[6], None),
        ],
    ));
    let failed = json!({
        "run_id": "run-recover",
        "flow": "webxui.workbench.delivery",
        "status": "failed",
        "started_at": "2027-01-02T16:58:00Z",
        "error": {"class": "implementation_error", "detail": "development 阶段仍有 2 张实施票未完成"},
        "input": {"project_id": "p1", "requirement_id": req_id, "effort": effort},
        "nodes": {
            "require": {"state": "succeeded"},
            "route": {"state": "succeeded", "output": {"next": "spec"}},
            "tickets": {"state": "succeeded"},
            "dev": {"state": "succeeded"},
            "dev_check": {"state": "failed"}
        }
    });
    *host.runs.lock().unwrap() = vec![json!({
        "run_id": "run-recover",
        "flow": "webxui.workbench.delivery",
        "status": "failed",
        "started_at": "2027-01-02T16:58:00Z"
    })];
    host.run_views
        .lock()
        .unwrap()
        .insert("run-recover".to_string(), failed);
    *agent.agent_sessions.lock().unwrap() = vec![json!({
        "id": "session-dev",
        "running": true,
        "managed_work_unit_id": "wu-run-recover:dev:1"
    })];

    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let requirement = &listed["requirements"][0];
    assert_eq!(requirement["status"], json!("running"), "{requirement}");
    assert_eq!(requirement["flow_active"], json!(true), "{requirement}");
    assert!(requirement["flow_error"].is_null(), "{requirement}");
    assert_eq!(requirement["flow_run"]["recovering"], json!(true));
    assert_eq!(requirement["flow_run"]["recovery_stage"], json!("dev"));
    assert_eq!(requirement["flow_run"]["status"], json!("running"));
    assert_eq!(requirement["flow_run"]["current_step"], json!("development"));
    assert_eq!(requirement["flow_run"]["steps"][3]["state"], json!("active"));
    assert_eq!(requirement["related_tickets"][0]["id"], json!("6"));
    assert_eq!(requirement["related_tickets"][0]["status"], json!("doing"));
    assert_eq!(requirement["related_tickets"][1]["status"], json!("todo"));

    let tickets = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let ticket6 = tickets["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ticket| ticket["id"] == json!("6"))
        .unwrap();
    assert_eq!(ticket6["status"], json!("doing"), "{ticket6}");
    assert_eq!(ticket6["recovery_active"], json!(true));
    assert_eq!(tracker.ticket_status(&effort, 6), "todo", "投影不得写回 Deck");

    agent.agent_sessions.lock().unwrap()[0]["running"] = json!(false);
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let requirement = &listed["requirements"][0];
    assert_eq!(requirement["status"], json!("stopped_failed"), "{requirement}");
    assert_eq!(requirement["flow_run"]["status"], json!("failed"));
    assert_eq!(requirement["flow_run"]["retry_node"], json!("dev"));
    assert_eq!(
        requirement["flow_error"]["message"],
        json!("development 阶段仍有 2 张实施票未完成")
    );
    let retried = call_ok(
        &wb,
        &host,
        "wb_requirement_run_action",
        json!({"project_id": "p1", "requirement_id": req_id, "action": "retry"}),
    );
    assert_eq!(retried["node"], json!("dev"), "{retried}");
    assert!(host
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "retry_run:run-recover:dev"));
}








#[test]
fn editor_refine_check_validates_without_writing() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let before = fs::read(workspace.join("webxui").join("current.json")).expect("current");
    let err = call_err(
        &wb,
        &host,
        "wb_editor_refine_check",
        json!({"project_id": "p1", "content": {"format": "other/1", "pages": []}}),
    );
    assert!(err.contains("format"), "{err}");
    let checked = call_ok(
        &wb,
        &host,
        "wb_editor_refine_check",
        json!({"project_id": "p1", "content": {"pages": [{"name": "a"}]}}),
    );
    assert_eq!(checked["ok"], json!(true));
    assert!(checked["fix_count"].as_u64().unwrap_or(0) >= 2);
    assert_eq!(checked["fixed"]["format"], json!("webxui-file/1"));
    let after = fs::read(workspace.join("webxui").join("current.json")).expect("current");
    assert_eq!(before, after, "refine_check 不落盘");
}



#[test]
fn releases_history_and_rollback_plan_use_workspace_metadata() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let releases = workspace.join("releases");
    fs::create_dir_all(&releases).expect("releases");
    let spk = workspace.join("app-0.1.0.spk");
    fs::write(&spk, b"spk").expect("spk");
    fs::write(
        releases.join("0.1.0.json"),
        serde_json::to_vec(&json!({
            "appId": "demo-app",
            "version": "0.1.0",
            "sourceRevision": "abc123",
            "publishedAtMs": 100,
            "mode": "thin",
            "platform": "x86_64-pc-windows-msvc",
            "components": [{"id": "demo", "version": "0.1.0", "spk": spk.to_string_lossy()}]
        }))
        .unwrap(),
    )
    .expect("release 0.1.0");
    fs::write(
        releases.join("0.1.1.json"),
        serde_json::to_vec(&json!({
            "appId": "demo-app",
            "version": "0.1.1",
            "sourceRevision": "def456",
            "publishedAtMs": 200,
            "mode": "thin",
            "platform": "x86_64-pc-windows-msvc",
            "components": [{"id": "demo", "version": "0.1.1", "spk": spk.to_string_lossy()}]
        }))
        .unwrap(),
    )
    .expect("release 0.1.1");
    let listed = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    assert_eq!(listed["total"], json!(2));
    assert_eq!(listed["latest"]["version"], json!("0.1.1"));
    assert_eq!(listed["previous"]["version"], json!("0.1.0"));
    let plan = call_ok(&wb, &host, "wb_release_rollback_plan", json!({"project_id": "p1"}));
    assert_eq!(plan["from_version"], json!("0.1.1"));
    assert_eq!(plan["to_version"], json!("0.1.0"));
    assert_eq!(plan["action"], json!("reinstall_previous"));
    assert_eq!(plan["install"]["requires_host_install"], json!(true));
    assert_eq!(plan["install"]["all_spk_exist"], json!(true));
    assert_eq!(plan["install"]["arguments"]["path"], json!(spk.to_string_lossy()));
    let explicit = call_ok(
        &wb,
        &host,
        "wb_release_rollback_plan",
        json!({"project_id": "p1", "to_version": "0.1.1"}),
    );
    assert_eq!(explicit["to_version"], json!("0.1.1"));
    let missing = call_err(
        &wb,
        &host,
        "wb_release_rollback_plan",
        json!({"project_id": "p1", "to_version": "9.9.9"}),
    );
    assert!(missing.contains("9.9.9"), "{missing}");
}


#[test]
fn diagnostics_reports_prerequisites_and_manual_checklist() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let definition = json!({
        "ir": "flow/2.0", "id": "webxui.workbench.delivery", "version": "1.0.0",
        "contract": {}, "interface": {},
        "graph": {"nodes": [{"id": "v", "kind": "value", "out": {"ok": true}}], "edges": []}
    });
    flows::register(&host, &json!({"definitions": [{"id": "webxui.workbench.delivery", "definition": definition}]}))
        .expect("register delivery flow");
    let report = call_ok(
        &wb,
        &host,
        "wb_diagnostics",
        json!({"project_id": "p1"}),
    );
    assert_eq!(report["ok"], json!(true), "{report}");
    let checks = report["checks"].as_array().expect("checks");
    for id in ["git", "project", "workspace", "workbench_layout", "agent", "flow_registered"] {
        let check = checks
            .iter()
            .find(|row| row["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing check {id}"));
        assert_eq!(check["ok"], json!(true), "{id}: {check}");
    }
    let manual = report["manual"].as_array().expect("manual");
    assert!(manual.iter().any(|row| row.as_str().unwrap_or("").contains("store")));
    assert!(manual.iter().any(|row| row.as_str().unwrap_or("").contains("skills_root")));
    let no_project = call_ok(&wb, &host, "wb_diagnostics", json!({}));
    assert!(no_project["checks"].as_array().unwrap().iter().any(|row| row["id"] == json!("agent")));
}

























































#[test]
fn publish_project_lookup_uses_registered_workspace_without_project_id() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let found = super::release::project_for_publish_workspace(&paths, None, &workspace)
        .expect("workspace lookup should find the registered complex project");
    assert_eq!(found.id, "p1");
    let explicit = super::release::project_for_publish_workspace(&paths, Some("p1"), &workspace)
        .expect("explicit id should match its workspace");
    assert_eq!(explicit.id, "p1");

    let trailing = PathBuf::from(format!(
        "{}{}",
        workspace.to_string_lossy(),
        std::path::MAIN_SEPARATOR
    ));
    assert!(
        super::release::project_for_publish_workspace(&paths, None, &trailing).is_some(),
        "workspace comparison should tolerate a trailing separator"
    );
    assert!(super::release::project_for_publish_workspace(
        &paths,
        None,
        &workspace.join("missing")
    )
    .is_none());
    assert!(super::release::project_for_publish_workspace(
        &paths,
        Some("p1"),
        &workspace.join("missing")
    )
    .is_none());

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn publish_project_lookup_accepts_linked_worktree_and_rejects_plain_subdirectories() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let worktree_parent = temp_dir("publish-linked-worktree");
    let worktree = worktree_parent.join("shared");
    let status = std::process::Command::new("git")
        .args(["-C"])
        .arg(&workspace)
        .args(["worktree", "add", "-b", "test-publish-linked-worktree"])
        .arg(&worktree)
        .output()
        .expect("git worktree add");
    assert!(
        status.status.success(),
        "worktree add failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(worktree.join(".git").exists());

    let by_workspace = super::release::project_for_publish_workspace(&paths, None, &worktree)
        .expect("linked worktree should resolve to the registered complex project");
    assert_eq!(by_workspace.id, "p1");
    let explicit =
        super::release::project_for_publish_workspace(&paths, Some("p1"), &worktree)
            .expect("explicit project id should accept its linked worktree");
    assert_eq!(explicit.id, "p1");
    assert!(
        super::release::project_for_publish_workspace(
            &paths,
            Some("p1"),
            &worktree.join(".workbench")
        )
        .is_none(),
        "a plain subdirectory must not be mistaken for a linked worktree"
    );
    assert!(
        super::release::project_for_publish_workspace(
            &paths,
            None,
            &worktree.join("missing")
        )
        .is_none()
    );

    let _ = std::process::Command::new("git")
        .args(["-C"])
        .arg(&workspace)
        .args(["worktree", "remove", "--force"])
        .arg(&worktree)
        .output();
    let _ = fs::remove_dir_all(&worktree_parent);
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}













#[test]
fn project_auto_approval_settings_are_host_side_normalized_and_persisted() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let initial = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_get",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(
        initial["auto_approval"],
        json!({
            "version": 2,
            "questions": { "stages": [], "mode": "recommended" },
            "tools": { "auto_approve": false },
        }),
        "{initial}"
    );

    let saved = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": {
                    "stages": [
                        "development",
                        "requirement",
                        "tickets",
                        "quality",
                        "prototype",
                        "development"
                    ],
                    "mode": "recommended"
                },
                "tools": { "auto_approve": true }
            }
        }),
    );
    assert_eq!(
        saved["auto_approval"]["questions"]["stages"],
        json!(["development", "requirement", "tickets", "quality", "prototype"])
    );
    assert_eq!(
        saved["auto_approval"]["tools"]["auto_approve"],
        json!(true)
    );
    assert!(saved["auto_approval"].get("gates").is_none());
    let project = call_ok(
        &wb,
        &host,
        "wb_project_get",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(project["auto_approval"], saved["auto_approval"]);

    let registry: Value = serde_json::from_slice(
        &fs::read(paths.data.join("workbench").join("projects.json")).expect("registry"),
    )
    .expect("registry json");
    assert_eq!(
        registry["projects"]["p1"]["auto_approval"],
        saved["auto_approval"]
    );
    let workspace_meta: Value = serde_json::from_slice(
        &fs::read(workspace.join(".workbench").join("project.json")).expect("project meta"),
    )
    .expect("project meta json");
    assert!(workspace_meta.get("auto_approval").is_none(), "{workspace_meta}");

    let legacy_gates = call_err(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G1": true } }
        }),
    );
    assert!(legacy_gates.contains("gates"), "{legacy_gates}");
    let old_version = call_err(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "version": 1 }
        }),
    );
    assert!(old_version.contains("version"), "{old_version}");
    let invalid_stage = call_err(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "questions": { "stages": ["release"] } }
        }),
    );
    assert!(invalid_stage.contains("release"), "{invalid_stage}");
    let invalid_mode = call_err(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "questions": { "mode": 1 } }
        }),
    );
    assert!(invalid_mode.contains("mode"), "{invalid_mode}");
    let invalid_tool = call_err(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "tools": { "auto_approve": "yes" } }
        }),
    );
    assert!(invalid_tool.contains("auto_approve"), "{invalid_tool}");

    let without_tools = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "questions": { "stages": ["requirement"] } }
        }),
    );
    assert_eq!(
        without_tools["auto_approval"]["tools"]["auto_approve"],
        json!(false),
        "{without_tools}"
    );

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn project_auto_approval_syncs_running_managed_policies_to_agent() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let saved = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["requirement"], "mode": "recommended" },
                "tools": { "auto_approve": true }
            }
        }),
    );
    assert_eq!(saved["managed_policy_sync"]["ok"], json!(true), "{saved}");
    let calls = agent.calls_named("managed_policy_update");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        calls[0].1["workspace"],
        json!(workspace.to_string_lossy().to_string())
    );
    assert_eq!(
        calls[0].1["auto_approval"]["tools"]["auto_approve"],
        json!(true)
    );
    let _ = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_get",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(agent.calls_named("managed_policy_update").len(), 2);

    *agent.managed_policy_error.lock().unwrap() = Some("agent busy".to_string());
    let failed_sync = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "tools": { "auto_approve": false } }
        }),
    );
    assert_eq!(failed_sync["ok"], json!(true));
    assert_eq!(
        failed_sync["auto_approval"]["tools"]["auto_approve"],
        json!(false)
    );
    assert!(failed_sync["managed_policy_sync_error"]
        .as_str()
        .is_some_and(|text| text.contains("agent busy")));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn project_auto_approval_reads_v1_settings_without_dropping_questions_or_tools() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let registry_path = paths.data.join("workbench").join("projects.json");
    let mut registry: Value =
        serde_json::from_slice(&fs::read(&registry_path).expect("registry")).expect("registry json");
    registry["projects"]["p1"]["auto_approval"] = json!({
        "version": 1,
        "gates": { "G1": true, "G2": true, "G4": true },
        "questions": {
            "stages": ["requirement", "spec", "complete", "spec", "development", "prototype"],
            "mode": "recommended"
        },
        "tools": { "auto_approve": true }
    });
    fs::write(
        &registry_path,
        serde_json::to_vec_pretty(&registry).expect("registry json"),
    )
    .expect("write registry");

    let migrated = call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_get",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(
        migrated["auto_approval"],
        json!({
            "version": 2,
            "questions": {
                "stages": [
                    "requirement",
                    "tickets",
                    "quality",
                    "development",
                    "prototype"
                ],
                "mode": "recommended"
            },
            "tools": { "auto_approve": true }
        }),
        "{migrated}"
    );
    let project = call_ok(
        &wb,
        &host,
        "wb_project_get",
        json!({ "project_id": "p1" }),
    );
    assert_eq!(project["auto_approval"], migrated["auto_approval"]);

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn requirement_status_and_start_guard_follow_latest_delivery_run() {
    let paths = paths();
    let wb = agent_workbench(&paths, Arc::new(FakeAgent::default()));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "需求 A"}),
    );
    let requirement_a = first["requirement"]["id"].as_str().unwrap().to_string();
    let second = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "需求 B", "blocked_by": [requirement_a]}),
    );
    let requirement_b = second["requirement"]["id"].as_str().unwrap().to_string();
    let started = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_a}),
    );
    let effort_a = started["effort"].as_str().unwrap().to_string();
    assert_eq!(started["started"], json!(true));

    host.runs.lock().unwrap().push(json!({
        "run_id": "run-active",
        "status": "parked",
        "started_at": "2026-01-01T00:00:00Z"
    }));
    host.run_views.lock().unwrap().insert(
        "run-active".to_string(),
        json!({
            "run_id": "run-active",
            "status": "parked",
            "parked_node": "require",
            "started_at": "2026-01-01T00:00:00Z",
            "input": {
                "project_id": "p1",
                "requirement_id": requirement_a,
                "effort": effort_a
            },
            "nodes": {
                "require": {"state": "started"}
            }
        }),
    );
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let rows = listed["requirements"].as_array().unwrap();
    let a = rows.iter().find(|row| row["id"] == json!(requirement_a)).unwrap();
    let b = rows.iter().find(|row| row["id"] == json!(requirement_b)).unwrap();
    assert_eq!(a["status"], json!("waiting"), "{a}");
    assert_eq!(a["flow_active"], json!(true), "{a}");
    assert_eq!(a["flow_run"]["steps"].as_array().map(Vec::len), Some(7), "{a}");
    assert_eq!(a["flow_run"]["steps"][0]["state"], json!("waiting"), "{a}");
    assert_eq!(b["status"], json!("blocked"), "{b}");
    assert_eq!(b["blocked_by_unmet"], json!([requirement_a]), "{b}");

    let active = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_a}),
    );
    assert_eq!(active["started"], json!(false));
    assert_eq!(active["reason"], json!("active_run"));
    let blocked = call_err(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_b}),
    );
    assert!(blocked.contains("阻塞"), "{blocked}");

    for run in host.runs.lock().unwrap().iter_mut() {
        if run["run_id"] == json!("run-active") {
            run["status"] = json!("succeeded");
        }
    }
    if let Some(view) = host.run_views.lock().unwrap().get_mut("run-active") {
        view["status"] = json!("succeeded");
    }
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-done",
        "status": "succeeded",
        "started_at": "2026-01-02T00:00:00Z"
    }));
    host.run_views.lock().unwrap().insert(
        "run-done".to_string(),
        json!({
            "run_id": "run-done",
            "status": "succeeded",
            "started_at": "2026-01-02T00:00:00Z",
            "input": {
                "project_id": "p1",
                "requirement_id": requirement_a,
                "effort": effort_a
            }
        }),
    );
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let rows = listed["requirements"].as_array().unwrap();
    assert_eq!(
        rows.iter().find(|row| row["id"] == json!(requirement_a)).unwrap()["status"],
        json!("completed")
    );
    assert_eq!(
        rows.iter().find(|row| row["id"] == json!(requirement_b)).unwrap()["status"],
        json!("pending")
    );
    let completed = call_err(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_a}),
    );
    assert!(completed.contains("已完成"), "{completed}");
    let started_b = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_b}),
    );
    assert_eq!(started_b["started"], json!(true), "{started_b}");

    let third = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "需求 C"}),
    );
    let requirement_c = third["requirement"]["id"].as_str().unwrap().to_string();
    call_ok(
        &wb,
        &host,
        "wb_requirements_update",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_a,
            "blocked_by": [requirement_c]
        }),
    );
    let cycle = call_err(
        &wb,
        &host,
        "wb_requirements_update",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_c,
            "blocked_by": [requirement_a]
        }),
    );
    assert!(cycle.contains("循环依赖"), "{cycle}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn flow_ticket_project_projects_status_labels_and_comments_idempotently() {
    let paths = paths();
    let mut snapshot = deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "实现登录", "todo", &[], None)],
    );
    snapshot["efforts"][0]["issues"][0]["labels"] = json!(["bug"]);
    let tracker = FakeTracker::seeded(snapshot);
    let wb = workbench_with_tracker(&paths, tracker);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let projected = call_ok(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "status": "done",
            "remove_labels": ["bug"],
            "add_labels": ["verified"],
            "comment": "测试通过"
        }),
    );
    assert_eq!(projected["changed"], json!(true), "{projected}");
    assert_eq!(projected["ticket"]["status"], json!("done"), "{projected}");
    assert_eq!(projected["ticket"]["labels"], json!(["verified"]), "{projected}");
    let repeated = call_ok(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "status": "done",
            "remove_labels": ["bug"],
            "add_labels": ["verified"]
        }),
    );
    assert_eq!(repeated["changed"], json!(false), "{repeated}");
    let reopen_attempt = call_ok(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "status": "doing"
        }),
    );
    assert_eq!(
        reopen_attempt["changed"],
        json!(false),
        "done 票不得被 doing 重新打开：{reopen_attempt}"
    );
    assert_eq!(
        reopen_attempt["ticket"]["status"],
        json!("done"),
        "{reopen_attempt}"
    );
    let invalid = call_err(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "status": "resolved"
        }),
    );
    assert!(invalid.contains("todo/doing/blocked/done"), "{invalid}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn project_modes_route_past_prototype_only_where_configured() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    for (id, flags, expected) in [
        ("p-normal", json!({}), "prototype"),
        ("p-headless", json!({"headless": true}), "spec"),
        ("p-self-ui", json!({"self_hosted_ui": true}), "spec"),
        ("p-fast", json!({"fast_mode": true}), "spec"),
    ] {
        let workspace = temp_dir(id);
        let mut create = json!({
            "project_id": id,
            "workspace": workspace.to_string_lossy(),
            "title": id,
            "kind": "complex"
        });
        if let Some(object) = flags.as_object() {
            for (key, value) in object {
                create[key] = value.clone();
            }
        }
        call_ok(&wb, &host, "wb_project_create", create);
        let routed = call_ok(
            &wb,
            &host,
            "wb_requirement_route",
            json!({"project_id": id}),
        );
        assert_eq!(routed["next"], json!(expected), "{id}: {routed}");
        let _ = fs::remove_dir_all(&workspace);
    }
    let _ = fs::remove_dir_all(&paths.data);
}

mod prompt_tests;


#[test]
fn flow_worktree_prepare_does_not_read_deck_projection_or_order() {
    let paths = paths();
    // FakeTracker 默认快照为空：旧实现会在这里因为找不到 deck 票据/顺序而失败。
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let prepared = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "not-in-deck-yet"}),
    );
    assert_eq!(prepared["worktree_key"], json!("not-in-deck-yet"));
    assert_eq!(prepared["serial_session"], json!(false));
    assert!(workspace.join(".worktrees").join("not-in-deck-yet").is_dir());
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn flow_worktree_prepare_serial_lane_shares_worktree_without_deck_gating() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "一", "todo", &[], None), (2, "二", "todo", &[], None)],
    ));
    let mut wb = workbench_with_tracker(&paths, tracker);
    let config = temp_dir("serial-config");
    fs::write(
        config.join("config.json"),
        r#"{"workbench":{"serial_development":true}}"#,
    )
    .unwrap();
    wb.set_config_path(Some(config.join("config.json")));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    // 串行车道也只决定共享 worktree key；票据顺序/状态由 flow 调度，不由 deck 投影驱动。
    let two = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "2"}),
    );
    assert_eq!(two["serial_session"], json!(true));
    assert_eq!(two["worktree_key"], json!("serial-session"));
    let one = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    assert_eq!(one["serial_session"], json!(true));
    assert_eq!(one["worktree_key"], json!("serial-session"));
    assert_eq!(one["worktree_branch"], json!("ticket/serial-session"));
    assert!(workspace.join(".worktrees").join("serial-session").is_dir());
    let one_again = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    assert_eq!(one_again["worktree_path"], two["worktree_path"]);

    // 串行车道集成默认保留共享 worktree（flow 传 keep_worktree=false 才清理）。
    let worktree_path = one["worktree_path"].as_str().unwrap().to_string();
    fs::write(Path::new(&worktree_path).join("serial.txt"), "serial\n").unwrap();
    let integrated = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_integrate",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "worktree_key": one["worktree_key"],
            "worktree_path": one["worktree_path"],
            "worktree_branch": one["worktree_branch"],
            "base_branch": one["base_branch"]
        }),
    );
    assert_eq!(integrated["integration"]["merged"], json!(true));
    assert_eq!(
        integrated["worktree_cleanup"]["reason"],
        json!("serial_session_waiting")
    );
    assert!(Path::new(&worktree_path).is_dir());
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}



#[test]
fn flow_verify_runs_explicit_commands_and_limits_cwd() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "一", "todo", &[], None)],
    ));
    let wb = workbench_with_tracker(&paths, tracker);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let args = if cfg!(windows) {
        json!(["/C", "echo flow-ok"])
    } else {
        json!(["-c", "echo flow-ok"])
    };
    let command = if cfg!(windows) { "cmd" } else { "sh" };
    let result = call_ok(
        &wb,
        &host,
        "wb_flow_verify",
        json!({
            "project_id": "p1",
            "commands": [{"name": "echo", "command": command, "args": args}]
        }),
    );
    assert_eq!(result["ok"], json!(true));
    assert_eq!(result["checks"][0]["success"], json!(true));
    assert!(
        result["checks"][0]["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("flow-ok"),
        "{result}"
    );
    let fail_args = if cfg!(windows) {
        json!(["/C", "exit 1"])
    } else {
        json!(["-c", "exit 1"])
    };
    let failed = call_ok(
        &wb,
        &host,
        "wb_flow_verify",
        json!({
            "project_id": "p1",
            "commands": [{"name": "fail", "command": command, "args": fail_args}]
        }),
    );
    assert_eq!(failed["ok"], json!(false));
    assert_eq!(failed["checks"][0]["success"], json!(false));
    assert_eq!(failed["checks"][0]["exit_code"], json!(1));
    let outside = temp_dir("outside");
    let error = call_err(
        &wb,
        &host,
        "wb_flow_verify",
        json!({
            "project_id": "p1",
            "workspace": outside.to_string_lossy(),
            "commands": [{"command": command, "args": args}]
        }),
    );
    assert!(error.contains("不在项目主工作区"), "{error}");
    let escape = call_err(
        &wb,
        &host,
        "wb_flow_verify",
        json!({
            "project_id": "p1",
            "commands": [{"command": command, "args": args, "cwd": ".."}]
        }),
    );
    assert!(escape.contains("cwd"), "{escape}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn flow_verify_cancellation_kills_running_command() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let (command, args) = if cfg!(windows) {
        (
            "powershell",
            json!(["-NoProfile", "-Command", "Start-Sleep -Seconds 10"]),
        )
    } else {
        ("sleep", json!(["10"]))
    };
    let cancel = svcd_plugin::Cancel::default();
    let cancel_thread = cancel.clone();
    let trigger = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        cancel_thread.cancel();
    });
    let started = std::time::Instant::now();
    let result = super::flow_actions::verify(
        &wb,
        &json!({
            "project_id": "p1",
            "commands": [{"name": "sleep", "command": command, "args": args}]
        }),
        &cancel,
    )
    .expect("verify result");
    trigger.join().unwrap();
    assert_eq!(result["cancelled"], json!(true), "{result}");
    assert_eq!(result["checks"][0]["cancelled"], json!(true), "{result}");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "验证取消应立即结束子进程，实际耗时 {:?}",
        started.elapsed()
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn flow_worktree_and_publish_serialize_on_shared_project_resources() {
    struct BlockingPublishOps {
        entered: Arc<(Mutex<usize>, std::sync::Condvar)>,
        release: Arc<(Mutex<bool>, std::sync::Condvar)>,
    }

    impl crate::flow_domain::FlowOps for BlockingPublishOps {
        fn template_build(
            &self,
            _arguments: Value,
            _cancel: &svcd_plugin::Cancel,
        ) -> Result<Value, String> {
            Ok(json!({"ok": true}))
        }

        fn publish_sync(
            &self,
            _arguments: Value,
            _cancel: &svcd_plugin::Cancel,
        ) -> Result<Value, String> {
            {
                let (state, condvar) = &*self.entered;
                let mut count = state.lock().unwrap();
                *count += 1;
                condvar.notify_all();
            }
            {
                let (state, condvar) = &*self.release;
                let mut release = state.lock().unwrap();
                while !*release {
                    release = condvar.wait(release).unwrap();
                }
            }
            Ok(json!({"ok": true, "fake_publish": true}))
        }
    }

    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let entered = Arc::new((Mutex::new(0usize), std::sync::Condvar::new()));
    let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let actions = Arc::new(crate::flow_domain::WebxuiFlowActions::with_ops(
        paths.inner.clone(),
        wb.clone(),
        BlockingPublishOps {
            entered: entered.clone(),
            release: release.clone(),
        },
    ));
    // 测试线程持有 worktree 锁，让 worktree_prepare 在持有共享资源键后停在
    // worktree 锁等待上；同项目 publish 必须等它释放后才能进入领域发布。
    let held_worktree = super::worktree::try_lock().expect("worktree lock");
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let prepare_actions = actions.clone();
    let prepare = std::thread::spawn(move || {
        let _ = started_tx.send(());
        prepare_actions.execute(
            "wb_flow_worktree_prepare",
            &json!({"project_id": "p1", "ticket_id": "1"}),
            &svcd_plugin::Cancel::default(),
        )
    });
    started_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let publish_actions = actions.clone();
    let publish_workspace = workspace.to_string_lossy().to_string();
    let publish = std::thread::spawn(move || {
        publish_actions.execute(
            "wb_flow_publish",
            &json!({
                "id": "serial-app",
                "project_id": "p1",
                "workspace": publish_workspace,
                "target": {}
            }),
            &svcd_plugin::Cancel::default(),
        )
    });
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        *entered.0.lock().unwrap(),
        0,
        "worktree 准备持有共享资源键时，publish 不得进入"
    );
    drop(held_worktree);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    {
        let (state, condvar) = &*entered;
        let mut count = state.lock().unwrap();
        while *count == 0 && std::time::Instant::now() < deadline {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let (next, _) = condvar.wait_timeout(count, left).unwrap();
            count = next;
        }
        assert_eq!(*count, 1, "worktree 准备结束后 publish 应进入");
    }
    {
        let (state, condvar) = &*release;
        *state.lock().unwrap() = true;
        condvar.notify_all();
    }
    match prepare.join().unwrap() {
        crate::flow_worker::DomainOutcome::Completed(_) => {}
        other => panic!("worktree prepare should complete: {other:?}"),
    }
    match publish.join().unwrap() {
        crate::flow_worker::DomainOutcome::Completed(_) => {}
        other => panic!("publish should complete: {other:?}"),
    }
    assert!(workspace.join(".worktrees").join("1").is_dir());
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_start_registers_agent_project_assigns_effort_and_reuses_an_active_run() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "从创建需求到发布"}),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let started = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    let effort = started["effort"].as_str().expect("effort").to_string();
    assert_eq!(started["started"], json!(true));
    assert_eq!(effort, format!("demo-app-{requirement_id}"));
    let opened = agent.calls_named("project_open");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].1["path"], json!(workspace.to_string_lossy()));
    let start = host.starts.lock().unwrap().last().cloned().expect("start");
    assert_eq!(start["flow"], json!("webxui.workbench.delivery"));
    assert_eq!(start["input"]["project_id"], json!("p1"));
    assert_eq!(start["input"]["requirement_id"], json!(requirement_id));
    assert_eq!(start["input"]["effort"], json!(effort));
    assert_eq!(
        start["input"]["workspace"],
        json!(workspace.to_string_lossy())
    );

    let active_input = json!({
        "project_id": "p1",
        "requirement_id": requirement_id,
    });
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-active",
        "status": "parked",
        "input": active_input,
    }));
    host.run_views.lock().unwrap().insert(
        "run-active".to_string(),
        json!({
            "run_id": "run-active",
            "status": "parked",
            "input": active_input,
        }),
    );
    let active = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert_eq!(active["started"], json!(false));
    assert_eq!(active["reason"], json!("active_run"));
    assert_eq!(active["run"]["run_id"], json!("run-active"));
    assert_eq!(
        host.starts.lock().unwrap().len(),
        1,
        "活跃 delivery run 存在时不得重复启动"
    );
    assert_eq!(
        agent.calls_named("project_open").len(),
        1,
        "已有活跃 run 时不重复登记 Agent 项目"
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_start_does_not_start_flow_when_agent_project_registration_fails() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    *agent.project_open_error.lock().unwrap() = Some("agent unavailable".to_string());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "登记失败不启动"}),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let error = call_err(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert!(error.contains("Agent 项目登记失败"), "{error}");
    assert_eq!(agent.calls_named("project_open").len(), 1);
    assert!(
        host.starts.lock().unwrap().is_empty(),
        "Agent 项目登记失败时不得启动 flow"
    );

    let created_with_start = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "自动启动失败", "start_flow": true}),
    );
    assert!(
        created_with_start["flow_start_error"]
            .as_str()
            .is_some_and(|message| message.contains("Agent 项目登记失败")),
        "{created_with_start}"
    );
    assert_eq!(
        created_with_start["requirement"]["id"]
            .as_str()
            .map(str::to_string),
        Some("req-0002".to_string()),
        "需求本身仍应保存"
    );
    assert!(
        host.starts.lock().unwrap().is_empty(),
        "保存需求时登记失败也不得启动 flow"
    );

    *agent.project_open_error.lock().unwrap() = None;
    let retried = call_ok(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert_eq!(retried["started"], json!(true), "{retried}");
    assert_eq!(agent.calls_named("project_open").len(), 3);
    assert_eq!(
        host.starts.lock().unwrap().len(),
        1,
        "登记失败后解除故障可重试启动 run"
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_start_does_not_start_flow_when_agent_project_response_lacks_name() {
    let paths = paths();
    let agent = Arc::new(FakeAgent {
        project_open_response: Some(json!({ "ok": true, "project": {} })),
        ..FakeAgent::default()
    });
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "缺少项目名"}),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let error = call_err(
        &wb,
        &host,
        "wb_delivery_start",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    assert!(error.contains("没有返回项目名"), "{error}");
    assert!(
        host.starts.lock().unwrap().is_empty(),
        "Agent 登记响应缺少项目名时不得启动 flow"
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn requirement_create_with_start_flow_enters_delivery_flow() {
    let paths = paths();
    let wb = agent_workbench(&paths, Arc::new(FakeAgent::default()));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({
            "project_id": "p1",
            "title": "自动启动",
            "body": "创建后立即进入全链路",
            "start_flow": true
        }),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id");
    assert_eq!(created["delivery"]["started"], json!(true));
    assert!(created.get("flow_start_error").is_none());
    assert_eq!(
        created["requirement"]["effort"],
        json!(format!("demo-app-{requirement_id}"))
    );
    let start = host.starts.lock().unwrap().last().cloned().expect("start");
    assert_eq!(start["flow"], json!("webxui.workbench.delivery"));
    assert_eq!(start["input"]["requirement_id"], json!(requirement_id));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_check_requires_spec_pages_tickets_and_all_tickets_done() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let wb = Workbench::with_agent_tracker(&paths, Arc::new(FakeAgent::default()), tracker.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({
            "project_id": "p1",
            "body": "阶段检查",
            "start_flow": true
        }),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let effort = created["delivery"]["effort"]
        .as_str()
        .expect("effort")
        .to_string();
    let check_args = |stage: &str| {
        json!({
            "project_id": "p1",
            "requirement_id": requirement_id,
            "effort": effort,
            "stage": stage
        })
    };
    let missing = call_err(
        &wb,
        &host,
        "wb_flow_delivery_check",
        check_args("requirement"),
    );
    assert!(missing.contains("map"), "{missing}");
    let mut snapshot = deck_snapshot(&effort, Some("# spec"), &[]);
    snapshot["efforts"][0]["map"] = json!({
        "path": format!(".scratch/{effort}/map.md"),
        "title": "地图",
        "status": "open",
        "body": "# map",
    });
    tracker.set_snapshot(snapshot);
    let requirement = call_ok(
        &wb,
        &host,
        "wb_flow_delivery_check",
        check_args("requirement"),
    );
    assert_eq!(requirement["ok"], json!(true));
    assert_eq!(requirement["map_present"], json!(true));
    let missing_pages = call_err(
        &wb,
        &host,
        "wb_flow_delivery_check",
        check_args("prototype"),
    );
    assert!(missing_pages.contains("Svelte"), "{missing_pages}");
    fs::create_dir_all(workspace.join("webxui").join("pages")).unwrap();
    fs::write(
        workspace.join("webxui").join("pages").join("home.svelte"),
        "<script>let data = $state({ ok: true });</script><div data-wx-id=\"root\">hello</div>\n",
    )
    .unwrap();
    let committed = call_ok(
        &wb,
        &host,
        "wb_flow_main_commit",
        json!({"project_id": "p1", "message": "chore: test checkpoint"}),
    );
    assert_eq!(committed["committed"], json!(true));
    let repeated = call_ok(
        &wb,
        &host,
        "wb_flow_main_commit",
        json!({"project_id": "p1", "message": "chore: test checkpoint"}),
    );
    assert_eq!(repeated["committed"], json!(false));
    let prototype = call_ok(
        &wb,
        &host,
        "wb_flow_delivery_check",
        check_args("prototype"),
    );
    assert_eq!(prototype["pages"], json!(1));

    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[(1, "实现", "todo", &[], None)],
    ));
    let tickets = call_ok(&wb, &host, "wb_flow_delivery_check", check_args("tickets"));
    assert_eq!(tickets["tickets"]["open"], json!(1));
    let dev_open = call_err(
        &wb,
        &host,
        "wb_flow_delivery_check",
        check_args("development"),
    );
    assert!(dev_open.contains("未完成"), "{dev_open}");
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[(1, "实现", "done", &[], None)],
    ));
    let development = call_ok(
        &wb,
        &host,
        "wb_flow_delivery_check",
        check_args("development"),
    );
    assert_eq!(development["ok"], json!(true));
    assert_eq!(development["tickets"]["done"], json!(1));
    fs::write(workspace.join("quality-dirty.txt"), "dirty\n").unwrap();
    let dirty = call_err(&wb, &host, "wb_flow_delivery_check", check_args("quality"));
    assert!(dirty.contains("未提交"), "{dirty}");
    call_ok(
        &wb,
        &host,
        "wb_flow_main_commit",
        json!({"project_id": "p1", "message": "chore: quality fixes"}),
    );
    let quality = call_ok(&wb, &host, "wb_flow_delivery_check", check_args("quality"));
    assert_eq!(quality["ok"], json!(true));
    assert_eq!(quality["workspace_clean"], json!(true));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn dev_segments_order_open_tickets_by_dependencies_and_render_one_prompt_per_ticket() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "已完成", "done", &[], None),
            (2, "依赖已完成票", "todo", &[1], None),
            (3, "被四号票阻塞", "todo", &[4], None),
            (4, "基础票", "todo", &[], None),
            (5, "收尾票", "todo", &[3], None),
        ],
    )));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let segments = call_ok(
        &wb,
        &host,
        "wb_flow_dev_segments",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "workspace": workspace.to_string_lossy(),
        }),
    );
    assert_eq!(
        segments["ticket_ids"],
        json!(["2", "4", "3", "5"]),
        "open tickets must follow blocked_by order, not only numeric order"
    );
    assert_eq!(segments["count"], json!(4));
    let rows = segments["segments"].as_array().expect("segments");
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["ticket_id"], json!("2"));
    assert_eq!(rows[0]["ticket_title"], json!("依赖已完成票"));
    let task = rows[0]["task"].as_str().expect("rendered task");
    assert!(task.contains("依赖已完成票"), "{task}");
    assert!(task.contains("deck_issue_patch"), "{task}");
    assert!(!task.contains("status=doing"), "{task}");
    assert!(!task.contains("{{"), "{task}");
    assert_eq!(
        rows[0]["on_start"]["tool"],
        json!("webxui.wb_flow_ticket_project")
    );
    assert_eq!(rows[0]["on_start"]["arguments"]["project_id"], json!("p1"));
    assert_eq!(
        rows[0]["on_start"]["arguments"]["effort"],
        json!("demo-app")
    );
    assert_eq!(rows[0]["on_start"]["arguments"]["ticket_id"], json!("2"));
    assert_eq!(rows[0]["on_start"]["arguments"]["status"], json!("doing"));
    for row in rows {
        assert_eq!(
            row["on_start"]["arguments"]["ticket_id"],
            row["ticket_id"],
            "每段开工动作必须指向当前票：{row}"
        );
        assert_eq!(row["on_start"]["arguments"]["status"], json!("doing"));
    }
    assert!(rows.iter().all(|row| row["ticket_id"] != json!("1")));

    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (2, "环 A", "todo", &[3], None),
            (3, "环 B", "todo", &[2], None),
        ],
    ));
    let cycle = call_err(
        &wb,
        &host,
        "wb_flow_dev_segments",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "workspace": workspace.to_string_lossy(),
        }),
    );
    assert!(cycle.contains("环"), "{cycle}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn flow_worktree_effort_scope_shares_serial_worktree_without_ticket() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let effort = "demo-app-req-demo";
    let missing = call_err(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "effort": effort}),
    );
    assert!(missing.contains("ticket_id"), "{missing}");
    let prepared = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "effort": effort, "scope": "effort"}),
    );
    assert_eq!(prepared["scope"], json!("effort"));
    assert_eq!(prepared["ticket_id"], Value::Null);
    assert_eq!(prepared["serial_session"], json!(true));
    assert_eq!(
        prepared["worktree_key"],
        json!(format!("{effort}-serial-session"))
    );
    let repeated = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "effort": effort, "scope": "effort"}),
    );
    assert_eq!(repeated["worktree_key"], prepared["worktree_key"]);
    assert_eq!(repeated["worktree_path"], prepared["worktree_path"]);
    let worktree_path = PathBuf::from(prepared["worktree_path"].as_str().expect("path"));
    fs::write(worktree_path.join("delivery.txt"), "delivery\n").unwrap();
    let integrated = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_integrate",
        json!({
            "project_id": "p1",
            "effort": effort,
            "scope": "effort",
            "worktree_key": prepared["worktree_key"],
            "worktree_path": prepared["worktree_path"],
            "worktree_branch": prepared["worktree_branch"],
            "base_branch": prepared["base_branch"],
            "auto_commit": true,
            "cleanup": true,
            "keep_worktree": false,
            "commit_message": "chore: deliver requirement"
        }),
    );
    assert_eq!(integrated["integration"]["merged"], json!(true));
    assert_eq!(integrated["ticket_id"], Value::Null);
    assert!(workspace.join("delivery.txt").is_file());
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_flow_definition_is_acyclic_bound_and_has_stage_gates() {
    let text = include_str!("../../package/workbench-flows/workbench.delivery.json");
    let doc: Value = serde_json::from_str(text).expect("delivery flow json");
    assert_eq!(doc["id"], json!("webxui.workbench.delivery"));
    let nodes = doc["graph"]["nodes"].as_array().expect("nodes");
    let edges = doc["graph"]["edges"].as_array().expect("edges");
    let bindings = doc["bindings"].as_object().expect("bindings");
    let mut ids = BTreeSet::new();
    let mut uses = BTreeSet::new();
    for node in nodes {
        let id = node["id"].as_str().expect("node id");
        assert!(ids.insert(id.to_string()), "duplicate node {id}");
        if let Some(usage) = node.get("uses").and_then(Value::as_str) {
            assert!(
                bindings.contains_key(usage),
                "node {id} uses {usage} without binding"
            );
            uses.insert(usage.to_string());
        }
    }
    assert_eq!(
        uses,
        bindings.keys().cloned().collect::<BTreeSet<_>>(),
        "bindings must exactly cover uses"
    );
    let mut indegree: BTreeMap<&str, usize> = ids.iter().map(|id| (id.as_str(), 0_usize)).collect();
    for edge in edges {
        let from = edge["from"].as_str().expect("edge from");
        let to = edge["to"].as_str().expect("edge to");
        assert!(ids.contains(from), "unknown edge from {from}");
        assert!(ids.contains(to), "unknown edge to {to}");
        *indegree.get_mut(to).expect("indegree to") += 1;
    }
    let mut ready: Vec<&str> = indegree
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| *id)
        .collect();
    let mut visited = 0_usize;
    while let Some(id) = ready.pop() {
        visited += 1;
        for edge in edges {
            if edge["from"].as_str() == Some(id) {
                let to = edge["to"].as_str().expect("edge to");
                let count = indegree.get_mut(to).expect("indegree");
                *count -= 1;
                if *count == 0 {
                    ready.push(to);
                }
            }
        }
    }
    assert_eq!(visited, nodes.len(), "delivery flow graph must be acyclic");
    for gate in ["g1", "g2", "g4"] {
        let found = nodes.iter().any(|node| {
            node["kind"] == json!("activity")
                && node["uses"] == json!("managed_turn@0")
                && node["in"]["gate"]["id"] == json!(gate)
                && node["in"]["gate"]["approve"] == json!("approve")
        });
        assert!(found, "missing stage gate {gate}");
    }
    let released = nodes
        .iter()
        .find(|node| node["id"] == json!("released"))
        .expect("released sink");
    assert_eq!(released["kind"], json!("value"));
    assert_eq!(
        released["out"]["releasePath"],
        json!({"$from": "/nodes/publish/out/releasePath"})
    );
    let tickets_prompt = nodes
        .iter()
        .find(|node| node["id"] == json!("tickets_prompt"))
        .expect("tickets prompt");
    assert_eq!(
        tickets_prompt["join"],
        json!("any"),
        "prototype and G1-skip branches converge at tickets_prompt"
    );
    let dev = nodes
        .iter()
        .find(|node| node["id"] == json!("dev"))
        .expect("dev activity");
    assert_eq!(
        dev["in"]["segments"],
        json!({"$from": "/nodes/dev_segments/out/segments"}),
        "dev must run one managed turn per ticket"
    );
    assert!(
        nodes.iter().any(|node| {
            node["id"] == json!("dev_segments")
                && node["uses"] == json!("webxui.wb_flow_dev_segments@0")
        }),
        "dev segments must be generated from dependency-ordered tickets"
    );
    assert!(
        !nodes.iter().any(|node| node["id"] == json!("dev_prompt")),
        "the old single all-tickets dev prompt must be retired"
    );
    let dev_commit = nodes
        .iter()
        .find(|node| node["id"] == json!("dev_commit"))
        .expect("post-dev metadata commit");
    assert_eq!(dev_commit["uses"], json!("webxui.wb_flow_main_commit@0"));
    assert!(
        edges.iter().any(|edge| {
            edge["from"] == json!("dev")
                && edge["to"] == json!("dev_commit")
                && edge.get("when").is_none()
        }),
        "dev must commit ticket metadata before integration"
    );
    assert!(
        edges.iter().any(|edge| {
            edge["from"] == json!("dev_commit")
                && edge["to"] == json!("integrate")
                && edge.get("when").is_none()
        }),
        "dev_commit must continue to integrate"
    );
}

struct BugfixFixture {
    paths: TestPaths,
    wb: Workbench,
    host: FakeHost,
    agent: Arc<FakeAgent>,
    tracker: Arc<FakeTracker>,
    workspace: PathBuf,
    requirement_id: String,
    effort: String,
    ticket_id: String,
}

fn bugfix_snapshot(
    effort: &str,
    tickets: &[(u64, &str, &str, &[u64], Option<&str>)],
    bug_index: usize,
) -> Value {
    let mut snapshot = deck_snapshot(effort, Some("# spec"), tickets);
    snapshot["efforts"][0]["issues"][bug_index]["labels"] =
        json!(["bug", "needs-triage"]);
    snapshot["efforts"][0]["issues"][bug_index]["type"] = json!("bug");
    snapshot
}

fn bugfix_fixture() -> BugfixFixture {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let agent = Arc::new(FakeAgent::default());
    let agent_host: Arc<dyn super::agent_host::AgentHost> = agent.clone();
    let tracker_host: Arc<dyn TrackerHost> = tracker.clone();
    let wb = Workbench::with_agent_tracker(&paths, agent_host, tracker_host);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({
            "project_id": "p1",
            "body": "修复缺陷",
            "start_flow": true
        }),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let effort = created["delivery"]["effort"]
        .as_str()
        .expect("effort")
        .to_string();
    tracker.set_snapshot(bugfix_snapshot(
        &effort,
        &[(9, "安装后启动失败", "todo", &[], None)],
        0,
    ));
    BugfixFixture {
        paths,
        wb,
        host,
        agent,
        tracker,
        workspace,
        requirement_id,
        effort,
        ticket_id: "9".to_string(),
    }
}

fn push_active_run(fixture: &BugfixFixture, flow: &str, run_id: &str, input: Value) {
    push_active_run_in_stage(fixture, flow, run_id, input, None);
}

fn push_active_run_in_stage(
    fixture: &BugfixFixture,
    flow: &str,
    run_id: &str,
    input: Value,
    parked_node: Option<&str>,
) {
    let mut run = json!({
        "run_id": run_id,
        "status": "parked",
        "flow": flow,
        "input": input,
    });
    if let Some(node) = parked_node {
        run["parked_node"] = json!(node);
    }
    fixture.host.runs.lock().unwrap().push(run.clone());
    fixture
        .host
        .run_views
        .lock()
        .unwrap()
        .insert(run_id.to_string(), run);
}

fn bugfix_start_args(fixture: &BugfixFixture) -> Value {
    json!({
        "project_id": "p1",
        "effort": fixture.effort.as_str(),
        "ticket_id": fixture.ticket_id.as_str(),
    })
}

impl BugfixFixture {
    fn cleanup(self) {
        let _ = fs::remove_dir_all(&self.workspace);
        let _ = fs::remove_dir_all(&self.paths.data);
    }
}

#[test]
fn bugfix_start_ignores_completed_requirement() {
    let fixture = bugfix_fixture();
    let input = json!({
        "project_id": "p1",
        "requirement_id": fixture.requirement_id.as_str(),
    });
    let run = json!({
        "run_id": "run-completed",
        "status": "succeeded",
        "flow": "webxui.workbench.delivery",
        "input": input,
    });
    fixture.host.runs.lock().unwrap().push(run.clone());
    fixture
        .host
        .run_views
        .lock()
        .unwrap()
        .insert("run-completed".to_string(), run);
    let listed = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_requirements_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(listed["requirements"][0]["status"], json!("completed"));

    let opens_before = fixture.agent.calls_named("project_open").len();
    let started = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_bugfix_start",
        bugfix_start_args(&fixture),
    );
    assert_eq!(started["started"], json!(true), "{started}");
    assert_eq!(started["flow"], json!("webxui.workbench.bugfix"));
    assert_eq!(
        started["requirement_id"],
        json!(fixture.requirement_id.as_str())
    );
    let start = fixture
        .host
        .starts
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("bugfix start");
    assert_eq!(start["flow"], json!("webxui.workbench.bugfix"));
    assert_eq!(start["input"]["project_id"], json!("p1"));
    assert_eq!(start["input"]["ticket_id"], json!("9"));
    assert_eq!(start["input"]["ticket_title"], json!("安装后启动失败"));
    assert_eq!(start["input"]["effort"], json!(fixture.effort.as_str()));
    assert_eq!(
        start["input"]["workspace"],
        json!(fixture.workspace.to_string_lossy().to_string())
    );
    assert_eq!(
        fixture.agent.calls_named("project_open").len(),
        opens_before + 1
    );
    fixture.cleanup();
}

#[test]
fn bugfix_start_only_accepts_open_bugs() {
    let non_bug = bugfix_fixture();
    non_bug.tracker.set_snapshot(deck_snapshot(
        &non_bug.effort,
        Some("# spec"),
        &[(8, "普通实施票", "todo", &[], None)],
    ));
    let error = call_err(
        &non_bug.wb,
        &non_bug.host,
        "wb_bugfix_start",
        json!({
            "project_id": "p1",
            "effort": non_bug.effort.as_str(),
            "ticket_id": "8",
        }),
    );
    assert!(error.contains("只有缺陷票"), "{error}");
    non_bug.cleanup();

    let done = bugfix_fixture();
    done.tracker.set_snapshot(bugfix_snapshot(
        &done.effort,
        &[(9, "已完成缺陷", "done", &[], None)],
        0,
    ));
    let error = call_err(
        &done.wb,
        &done.host,
        "wb_bugfix_start",
        json!({
            "project_id": "p1",
            "effort": done.effort.as_str(),
            "ticket_id": "9",
        }),
    );
    assert!(error.contains("已完成"), "{error}");
    done.cleanup();
}

#[test]
fn bugfix_start_honors_ticket_blockers() {
    let fixture = bugfix_fixture();
    fixture.tracker.set_snapshot(bugfix_snapshot(
        &fixture.effort,
        &[
            (9, "被阻塞缺陷", "todo", &[10], None),
            (10, "阻塞票", "todo", &[], None),
        ],
        0,
    ));
    let error = call_err(
        &fixture.wb,
        &fixture.host,
        "wb_bugfix_start",
        bugfix_start_args(&fixture),
    );
    assert!(error.contains("被未完成票据阻塞"), "{error}");
    assert!(error.contains("10"), "{error}");
    fixture.cleanup();
}

#[test]
fn bugfix_start_is_idempotent_for_active_ticket() {
    let fixture = bugfix_fixture();
    let started = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_bugfix_start",
        bugfix_start_args(&fixture),
    );
    assert_eq!(started["started"], json!(true), "{started}");
    let starts = fixture.host.starts.lock().unwrap().len();
    push_active_run(
        &fixture,
        "webxui.workbench.bugfix",
        "run-bugfix-active",
        json!({
            "project_id": "p1",
            "requirement_id": fixture.requirement_id.as_str(),
            "effort": fixture.effort.as_str(),
            "ticket_id": fixture.ticket_id.as_str(),
        }),
    );
    let active = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_bugfix_start",
        bugfix_start_args(&fixture),
    );
    assert_eq!(active["started"], json!(false), "{active}");
    assert_eq!(active["reason"], json!("active_run"));
    assert_eq!(active["run"]["run_id"], json!("run-bugfix-active"));
    assert_eq!(fixture.host.starts.lock().unwrap().len(), starts);
    fixture.cleanup();
}

#[test]
fn bugfix_start_reports_project_busy_for_other_bugfix_run() {
    let fixture = bugfix_fixture();
    push_active_run(
        &fixture,
        "webxui.workbench.bugfix",
        "run-bugfix-other",
        json!({
            "project_id": "p1",
            "requirement_id": fixture.requirement_id.as_str(),
            "effort": fixture.effort.as_str(),
            "ticket_id": "other",
        }),
    );
    let busy = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_bugfix_start",
        bugfix_start_args(&fixture),
    );
    assert_eq!(busy["started"], json!(false), "{busy}");
    assert_eq!(busy["reason"], json!("project_busy"));
    assert_eq!(busy["run"]["run_id"], json!("run-bugfix-other"));
    fixture.cleanup();
}

#[test]
fn bugfix_start_reports_active_delivery_run() {
    let fixture = bugfix_fixture();
    push_active_run(
        &fixture,
        "webxui.workbench.delivery",
        "run-delivery-active",
        json!({
            "project_id": "p1",
            "requirement_id": fixture.requirement_id.as_str(),
            "effort": fixture.effort.as_str(),
        }),
    );
    let busy = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_bugfix_start",
        bugfix_start_args(&fixture),
    );
    assert_eq!(busy["started"], json!(false), "{busy}");
    assert_eq!(busy["reason"], json!("active_delivery_run"));
    assert_eq!(busy["run"]["run_id"], json!("run-delivery-active"));
    fixture.cleanup();
}

#[test]
fn tickets_list_annotates_active_bugfix_run() {
    let fixture = bugfix_fixture();
    push_active_run(
        &fixture,
        "webxui.workbench.bugfix",
        "run-bugfix-active",
        json!({
            "project_id": "p1",
            "requirement_id": fixture.requirement_id.as_str(),
            "effort": fixture.effort.as_str(),
            "ticket_id": fixture.ticket_id.as_str(),
        }),
    );
    let listed = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_tickets_list",
        json!({"project_id": "p1"}),
    );
    let bug = listed["tickets"]
        .as_array()
        .expect("tickets")
        .iter()
        .find(|row| row["kind"] == json!("bug"))
        .expect("bug row");
    assert_eq!(bug["bugfix_active"], json!(true));
    assert_eq!(bug["bugfix_run_id"], json!("run-bugfix-active"));
    assert_eq!(bug["status"], json!("todo"));
    fixture.cleanup();
}

#[test]
fn tickets_list_annotates_active_bugfix_triage_stage() {
    let fixture = bugfix_fixture();
    push_active_run_in_stage(
        &fixture,
        "webxui.workbench.bugfix",
        "run-bugfix-triage",
        json!({
            "project_id": "p1",
            "requirement_id": fixture.requirement_id.as_str(),
            "effort": fixture.effort.as_str(),
            "ticket_id": fixture.ticket_id.as_str(),
        }),
        Some("triage"),
    );
    let listed = call_ok(
        &fixture.wb,
        &fixture.host,
        "wb_tickets_list",
        json!({"project_id": "p1"}),
    );
    let bug = listed["tickets"]
        .as_array()
        .expect("tickets")
        .iter()
        .find(|row| row["kind"] == json!("bug"))
        .expect("bug row");
    assert_eq!(bug["bugfix_active"], json!(true));
    assert_eq!(bug["bugfix_run_id"], json!("run-bugfix-triage"));
    assert_eq!(bug["bugfix_stage"], json!("triage"));
    assert_eq!(bug["status"], json!("todo"));
    fixture.cleanup();
}

#[test]
fn dev_segments_can_filter_one_ticket() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "已完成", "done", &[], None),
            (2, "票二", "todo", &[], None),
            (3, "票三", "todo", &[], None),
        ],
    )));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let filtered = call_ok(
        &wb,
        &host,
        "wb_flow_dev_segments",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "workspace": workspace.to_string_lossy(),
            "ticket_id": "3",
        }),
    );
    assert_eq!(filtered["ticket_ids"], json!(["3"]));
    assert_eq!(filtered["count"], json!(1));
    let rows = filtered["segments"].as_array().expect("segments");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["ticket_id"], json!("3"));
    let task = rows[0]["task"].as_str().expect("rendered task");
    assert!(task.contains("票三"), "{task}");
    assert!(!task.contains("{{"), "{task}");
    let done = call_err(
        &wb,
        &host,
        "wb_flow_dev_segments",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "workspace": workspace.to_string_lossy(),
            "ticket_id": "1",
        }),
    );
    assert!(done.contains("已完成"), "{done}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_check_ticket_stage_checks_only_named_ticket() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::seeded(bugfix_snapshot(
        "demo-app",
        &[
            (1, "缺陷一", "todo", &[], None),
            (2, "缺陷二", "done", &[], None),
        ],
        0,
    )));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let pending = call_err(
        &wb,
        &host,
        "wb_flow_delivery_check",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "stage": "ticket",
            "ticket_id": "1",
        }),
    );
    assert!(pending.contains("尚未完成"), "{pending}");
    let done = call_ok(
        &wb,
        &host,
        "wb_flow_delivery_check",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "stage": "ticket",
            "ticket_id": "2",
        }),
    );
    assert_eq!(done["ok"], json!(true));
    assert_eq!(done["stage"], json!("ticket"));
    assert_eq!(done["ticket_id"], json!("2"));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn delivery_check_triage_requires_ready_labels_and_an_open_bug() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::seeded(bugfix_snapshot(
        "demo-app",
        &[(1, "缺陷一", "todo", &[], None)],
        0,
    )));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let args = json!({
        "project_id": "p1",
        "effort": "demo-app",
        "stage": "triage",
        "ticket_id": "1",
    });
    let pending = call_err(&wb, &host, "wb_flow_delivery_check", args.clone());
    assert!(pending.contains("needs-triage"), "{pending}");

    let mut ready = bugfix_snapshot(
        "demo-app",
        &[(1, "缺陷一", "todo", &[], None)],
        0,
    );
    ready["efforts"][0]["issues"][0]["labels"] = json!(["bug", "ready-for-agent"]);
    tracker.set_snapshot(ready);
    let passed = call_ok(&wb, &host, "wb_flow_delivery_check", args.clone());
    assert_eq!(passed["ok"], json!(true));
    assert_eq!(passed["stage"], json!("triage"));
    assert_eq!(passed["labels"], json!(["bug", "ready-for-agent"]));

    let mut done = bugfix_snapshot(
        "demo-app",
        &[(1, "缺陷一", "done", &[], None)],
        0,
    );
    done["efforts"][0]["issues"][0]["labels"] = json!(["bug", "ready-for-agent"]);
    tracker.set_snapshot(done);
    let closed = call_err(&wb, &host, "wb_flow_delivery_check", args);
    assert!(closed.contains("已关闭"), "{closed}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn bugfix_flow_definition_is_dev_only_and_bound() {
    let text = include_str!("../../package/workbench-flows/workbench.bugfix.json");
    let doc: Value = serde_json::from_str(text).expect("bugfix flow json");
    assert_eq!(doc["id"], json!("webxui.workbench.bugfix"));
    let nodes = doc["graph"]["nodes"].as_array().expect("nodes");
    let edges = doc["graph"]["edges"].as_array().expect("edges");
    let bindings = doc["bindings"].as_object().expect("bindings");
    let mut ids = BTreeSet::new();
    let mut uses = BTreeSet::new();
    for node in nodes {
        let id = node["id"].as_str().expect("node id");
        assert!(ids.insert(id.to_string()), "duplicate node {id}");
        if let Some(usage) = node.get("uses").and_then(Value::as_str) {
            assert!(
                bindings.contains_key(usage),
                "node {id} uses {usage} without binding"
            );
            uses.insert(usage.to_string());
        }
        assert!(
            node.get("in").and_then(|value| value.get("gate")).is_none(),
            "bugfix flow must not add requirement-level gates"
        );
    }
    assert_eq!(
        uses,
        bindings.keys().cloned().collect::<BTreeSet<_>>(),
        "bindings must exactly cover uses"
    );
    let mut indegree: BTreeMap<&str, usize> = ids.iter().map(|id| (id.as_str(), 0_usize)).collect();
    for edge in edges {
        let from = edge["from"].as_str().expect("edge from");
        let to = edge["to"].as_str().expect("edge to");
        assert!(ids.contains(from), "unknown edge from {from}");
        assert!(ids.contains(to), "unknown edge to {to}");
        assert!(edge.get("when").is_none(), "bugfix flow must be linear");
        *indegree.get_mut(to).expect("indegree to") += 1;
    }
    let mut ready: Vec<&str> = indegree
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| *id)
        .collect();
    let mut visited = 0_usize;
    while let Some(id) = ready.pop() {
        visited += 1;
        for edge in edges {
            if edge["from"].as_str() == Some(id) {
                let to = edge["to"].as_str().expect("edge to");
                let count = indegree.get_mut(to).expect("indegree");
                *count -= 1;
                if *count == 0 {
                    ready.push(to);
                }
            }
        }
    }
    assert_eq!(visited, nodes.len(), "bugfix flow graph must be acyclic");
    let triage_prompt = nodes
        .iter()
        .find(|node| node["id"] == json!("triage_prompt"))
        .expect("bugfix triage prompt");
    assert_eq!(triage_prompt["uses"], json!("webxui.wb_prompt_render@0"));
    assert_eq!(triage_prompt["in"]["name"], json!("delivery-triage"));
    let triage = nodes
        .iter()
        .find(|node| node["id"] == json!("triage"))
        .expect("bugfix triage activity");
    assert_eq!(triage["in"]["stage"], json!("triage"));
    assert_eq!(triage["in"]["preset"], json!("webxui"));
    assert_eq!(triage["in"]["max_model_steps"], json!(32));
    assert_eq!(
        triage["in"]["workspace"],
        json!({"$from": "/input/workspace"})
    );
    let triage_commit = nodes
        .iter()
        .find(|node| node["id"] == json!("triage_commit"))
        .expect("bugfix triage commit");
    assert_eq!(triage_commit["uses"], json!("webxui.wb_flow_main_commit@0"));
    let triage_check = nodes
        .iter()
        .find(|node| node["id"] == json!("triage_check"))
        .expect("bugfix triage check");
    assert_eq!(triage_check["uses"], json!("webxui.wb_flow_delivery_check@0"));
    assert_eq!(triage_check["in"]["stage"], json!("triage"));
    assert_eq!(
        triage_check["in"]["ticket_id"],
        json!({"$from": "/input/ticket_id"})
    );
    assert!(edges.iter().any(|edge| {
        edge["from"] == json!("triage_check") && edge["to"] == json!("worktree")
    }));
    assert!(edges.iter().any(|edge| {
        edge["from"] == json!("policy") && edge["to"] == json!("triage_prompt")
    }));
    let dev = nodes
        .iter()
        .find(|node| node["id"] == json!("dev"))
        .expect("bugfix dev activity");
    assert_eq!(dev["in"]["stage"], json!("development"));
    assert_eq!(dev["in"]["preset"], json!("webxui"));
    assert_eq!(
        dev["in"]["segments"],
        json!({"$from": "/nodes/segments/out/segments"})
    );
    let worktree = nodes
        .iter()
        .find(|node| node["id"] == json!("worktree"))
        .expect("bugfix worktree");
    assert_eq!(worktree["in"]["scope"], json!("tickets"));
    assert_eq!(
        worktree["in"]["ticket_id"],
        json!({"$from": "/input/ticket_id"})
    );
    let check = nodes
        .iter()
        .find(|node| node["id"] == json!("check"))
        .expect("bugfix check");
    assert_eq!(check["in"]["stage"], json!("ticket"));
    assert_eq!(check["in"]["ticket_id"], json!({"$from": "/input/ticket_id"}));
    for forbidden in [
        "require",
        "proto",
        "tickets_prompt",
        "tickets",
        "quality",
        "build",
        "publish",
    ] {
        assert!(!ids.contains(forbidden), "unexpected requirement node {forbidden}");
    }
}

#[test]
fn prompt_render_supports_delivery_triage() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let rendered = call_ok(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "delivery-triage",
            "variables": {
                "project_id": "p1",
                "requirement_id": "req-0001",
                "effort": "demo-app",
                "workspace": "C:/demo",
                "ticket_id": "9",
                "ticket_title": "安装后启动失败",
            }
        }),
    );
    let prompt = rendered["prompt"].as_str().expect("triage prompt");
    assert!(prompt.contains("轻量 triage"), "{prompt}");
    assert!(prompt.contains("ready-for-agent"), "{prompt}");
    assert!(prompt.contains("安装后启动失败"), "{prompt}");
    assert!(!prompt.contains("{{"), "{prompt}");
    let _ = fs::remove_dir_all(&paths.data);
}
