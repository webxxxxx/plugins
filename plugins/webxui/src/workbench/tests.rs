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

fn agent_workbench_with_tracker(
    paths: &Paths,
    agent: Arc<FakeAgent>,
    tracker: Arc<FakeTracker>,
) -> Workbench {
    Workbench::with_agent_tracker(paths, agent, tracker)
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
    submits: Mutex<Vec<Value>>,
    cancels: Mutex<Vec<Value>>,
    starts: Mutex<Vec<Value>>,
    runs: Mutex<Vec<Value>>,
    run_views: Mutex<BTreeMap<String, Value>>,
    preview_base: Mutex<Option<String>>,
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

    fn submit_run(&self, arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("submit".to_string());
        self.submits.lock().unwrap().push(arguments);
        Ok(json!({ "accepted": true }))
    }

    fn list_runs(&self, _arguments: Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("list_runs".to_string());
        Ok(Value::Array(self.runs.lock().unwrap().clone()))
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

    fn preview_base(&self) -> Option<String> {
        self.preview_base.lock().unwrap().clone()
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
fn artifacts_bump_revision_and_stale_bases_are_rejected() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(&wb, &host, "wb_revision_get", json!({"project_id": "p1"}));
    let base = first["revision"].as_str().expect("revision").to_string();

    let put = call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({
            "project_id": "p1",
            "kind": "requirement",
            "content": "# 需求\n做一个小工具",
            "base_revision": base
        }),
    );
    let second = put["revision"]["revision"].as_str().expect("new revision");
    assert_ne!(second, base);

    let stale = call_err(
        &wb,
        &host,
        "wb_artifact_put",
        json!({
            "project_id": "p1",
            "kind": "prototype",
            "content": {"pages": [{"name": "home"}]},
            "base_revision": base
        }),
    );
    assert!(stale.contains("stale_revision"), "{stale}");
    assert_eq!(
        call_ok(
            &wb,
            &host,
            "wb_revision_check",
            json!({"project_id": "p1", "revision": base})
        )["stale"],
        json!(true)
    );
    assert_eq!(
        call_ok(
            &wb,
            &host,
            "wb_revision_check",
            json!({"project_id": "p1", "revision": second})
        )["stale"],
        json!(false)
    );

    let artifact = call_ok(
        &wb,
        &host,
        "wb_artifact_get",
        json!({"project_id": "p1", "kind": "requirement"}),
    );
    assert_eq!(artifact["artifact"]["content"], json!("# 需求\n做一个小工具"));
    let kinds = call_ok(&wb, &host, "wb_artifact_list", json!({"project_id": "p1"}));
    assert_eq!(kinds["kinds"], json!(["requirement"]));
}

#[test]
fn requirement_attachment_is_copied_and_exposed_for_requirement_chat() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let source = temp_dir("requirement-attachment-source");
    let source_file = source.join("shot.png");
    fs::write(&source_file, b"png-bytes").expect("source attachment");
    let blob = json!({
        "$blob": format!("sha256:{}", "a".repeat(64)),
        "path": source_file.to_string_lossy(),
        "size": 9,
    });
    let attached = call_ok(
        &wb,
        &host,
        "wb_artifact_attach",
        json!({
            "project_id": "p1",
            "kind": "requirement",
            "name": "shot.png",
            "mime": "image/png",
            "blob": blob,
        }),
    );
    assert_eq!(attached["attachment"]["kind"], json!("image"));
    assert_eq!(attached["attachment"]["size"], json!(9));
    let path = attached["attachment"]["path"].as_str().expect("attachment path");
    assert!(path.starts_with(".scratch/demo-app/attachments/requirement/"), "{path}");
    assert_eq!(
        fs::read(workspace.join(path)).expect("copied attachment"),
        b"png-bytes"
    );
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({
            "project_id": "p1",
            "kind": "requirement",
            "content": {
                "text": "参考截图",
                "attachments": [attached["attachment"]],
            },
        }),
    );
    let mode = call_ok(&wb, &host, "wb_requirement_mode", json!({"project_id": "p1"}));
    assert_eq!(mode["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(mode["attachments"][0]["path"], json!(path));
    let fetched = call_ok(
        &wb,
        &host,
        "wb_artifact_get",
        json!({"project_id": "p1", "kind": "requirement"}),
    );
    assert_eq!(fetched["artifact"]["content"]["text"], json!("参考截图"));
    assert_eq!(fetched["artifact"]["content"]["attachments"][0]["name"], json!("shot.png"));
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
fn tickets_validate_blockers_and_progress_is_derived() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A", "todo", &[], None),
            (2, "B", "todo", &[1], None),
            (3, "Map decision", "open", &[], Some("wayfinder:grilling")),
        ],
    ));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "r"}),
    );
    let list = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    assert_eq!(list["tracker"], json!("deck"));
    assert_eq!(list["tickets"][0]["id"], json!("1"));
    assert_eq!(list["tickets"][0]["status"], json!("todo"));
    assert_eq!(list["tickets"][0]["ready"], json!(true));
    assert_eq!(list["tickets"][1]["blocked_by"], json!(["1"]));
    assert_eq!(list["tickets"][1]["ready"], json!(false));
    assert_eq!(list["tickets"].as_array().unwrap().len(), 2, "wayfinder map-ticket 不进入实施票");
    let snapshot = call_ok(&wb, &host, "wb_tracker_snapshot", json!({"project_id": "p1"}));
    assert_eq!(snapshot["map_tickets"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["map_tickets"][0]["id"], json!("3"));
    assert_eq!(snapshot["tickets"].as_array().unwrap().len(), 2);
    let spec = call_ok(
        &wb,
        &host,
        "wb_artifact_get",
        json!({"project_id": "p1", "kind": "spec"}),
    );
    assert_eq!(spec["artifact"]["source"], json!("deck"));
    assert_eq!(spec["artifact"]["content"], json!("# spec"));
    let spec_err = call_err(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "spec", "content": "# spec"}),
    );
    assert!(spec_err.contains("deck tracker"), "{spec_err}");
    let progress = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(progress["tickets"]["total"], json!(2));
    assert_eq!(progress["tickets"]["todo"], json!(2));
    assert_eq!(progress["stages"][0]["done"], json!(true), "requirement stage");
    assert_eq!(progress["current_stage"], json!("prototype"), "{progress}");
    assert_eq!(progress["artifacts"]["spec"], json!(true));

    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A", "resolved", &[], None),
            (2, "B", "resolved", &[1], None),
        ],
    ));
    let progress = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(progress["tickets"]["done"], json!(2));
    assert_eq!(progress["tickets"]["all_done"], json!(true));
}

#[test]
fn decisions_open_idempotently_and_resolve_reopen_cancel() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let open = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "选择部署方式",
            "options": [
                {"id": "local", "label": "本地"},
                {"id": "remote", "label": "远端"}
            ],
            "allow_free_text": true,
            "resolver": {"kind": "human", "auto": false},
            "run_id": "run-1",
            "wait_id": "ask#1",
            "stage": "requirement",
            "source": "flow.on_pause"
        }),
    );
    let id = open["decision"]["id"].as_str().expect("id").to_string();
    assert_eq!(open["created"], json!(true));
    let again = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "重复回调不应新建",
            "run_id": "run-1",
            "wait_id": "ask#1"
        }),
    );
    assert_eq!(again["created"], json!(false));
    assert_eq!(again["idempotent"], json!(true));
    assert_eq!(again["decision"]["id"], json!(id));
    let pending = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    assert_eq!(pending["total"], json!(1));

    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": id, "answer": "local", "source": "human"}),
    );
    assert_eq!(resolved["decision"]["status"], json!("resolved"));
    assert_eq!(resolved["decision"]["answer"]["value"], json!("local"));
    assert_eq!(resolved["decision"]["resolution"]["source"], json!("human"));
    let err = call_err(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": id, "answer": "local"}),
    );
    assert!(err.contains("不是 pending"), "{err}");

    let reopened = call_ok(
        &wb,
        &host,
        "wb_decisions_reopen",
        json!({"project_id": "p1", "id": id, "question": "重新选择"}),
    );
    assert_eq!(reopened["decision"]["status"], json!("pending"));
    assert_eq!(reopened["decision"]["question"], json!("重新选择"));
    assert!(reopened["decision"]["history"].as_array().unwrap().len() >= 3);
    let free = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": id, "answer": {"free_text": "写本地脚本"}, "source": "ai"}),
    );
    assert_eq!(free["decision"]["answer"]["free_text"], json!("写本地脚本"));
    assert_eq!(free["decision"]["resolution"]["source"], json!("ai"));
    call_ok(
        &wb,
        &host,
        "wb_decisions_reopen",
        json!({"project_id": "p1", "id": id}),
    );
    let before = wb.wake_generation();
    let cancelled = call_ok(
        &wb,
        &host,
        "wb_decisions_cancel",
        json!({"project_id": "p1", "id": id, "reason": "不需要了"}),
    );
    assert_eq!(cancelled["decision"]["status"], json!("cancelled"));
    assert!(wb.wake_generation() > before, "取消 Decision 也必须唤醒等待方");
    let progress = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(progress["decisions"]["cancelled"], json!(1));
    assert_eq!(progress["decisions"]["pending"], json!(0));

    let no_free = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "固定选项",
            "options": ["甲", "乙"]
        }),
    );
    let no_free_id = no_free["decision"]["id"].as_str().expect("id");
    let err = call_err(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": no_free_id, "answer": "自定义"}),
    );
    assert!(err.contains("不允许自由文本"), "{err}");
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
fn requirements_crud_blockers_cycles_and_completion_from_deck_spec() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "做一个待办应用\n支持新增与完成"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("requirement id").to_string();
    assert_eq!(created["requirement"]["status"], json!("pending"));
    assert_eq!(created["requirement"]["effort"], Value::Null);
    assert_eq!(created["requirement"]["title"], json!("做一个待办应用"));
    assert!(!workspace
        .join(".scratch")
        .join("demo-app-req-0001")
        .exists());

    let second = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "title": "第二条", "body": "第二条原始需求"}),
    );
    let second_id = second["requirement"]["id"].as_str().expect("second id").to_string();
    let blocked = call_ok(
        &wb,
        &host,
        "wb_requirements_update",
        json!({"project_id": "p1", "requirement_id": second_id, "blocked_by": [req_id]}),
    );
    assert_eq!(blocked["requirement"]["status"], json!("blocked"));
    assert_eq!(blocked["requirement"]["blocked"], json!(true));

    let cycle = call_err(
        &wb,
        &host,
        "wb_requirements_update",
        json!({"project_id": "p1", "requirement_id": req_id, "blocked_by": [second_id]}),
    );
    assert!(cycle.contains("循环"), "{cycle}");

    let dependent = call_err(
        &wb,
        &host,
        "wb_requirements_delete",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert!(dependent.contains("阻塞引用"), "{dependent}");

    let project = store::project(&paths, "p1").expect("project");
    let effort = super::requirements::assign_effort(&paths, &project, &req_id)
        .expect("assign effort");
    assert_eq!(effort, "demo-app-req-0001");
    let mut snapshot = deck_snapshot(
        &effort,
        Some("规格"),
        &[(1, "修复缺陷", "done", &[], None)],
    );
    snapshot["efforts"][0]["issues"][0]["type"] = json!("bug");
    tracker.set_snapshot(snapshot.clone());
    let checking = call_ok(
        &wb,
        &host,
        "wb_requirements_list",
        json!({"project_id": "p1"}),
    );
    let first_row = checking["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(req_id))
        .unwrap();
    assert_eq!(first_row["status"], json!("completion_check"));
    assert_eq!(first_row["related_tickets"][0]["kind"], json!("bug"));
    let second_row = checking["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(second_id))
        .unwrap();
    assert_eq!(second_row["status"], json!("blocked"));

    snapshot["efforts"][0]["spec"]["status"] = json!("closed");
    tracker.set_snapshot(snapshot);
    let completed = call_ok(
        &wb,
        &host,
        "wb_requirements_list",
        json!({"project_id": "p1"}),
    );
    let first_row = completed["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(req_id))
        .unwrap();
    assert_eq!(first_row["status"], json!("completed"));
    let second_row = completed["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(second_id))
        .unwrap();
    assert_eq!(second_row["status"], json!("pending"));
    assert_eq!(second_row["blocked"], json!(false));

    let deleted = call_ok(
        &wb,
        &host,
        "wb_requirements_delete",
        json!({"project_id": "p1", "requirement_id": second_id}),
    );
    assert_eq!(deleted["deleted"], json!(second_id));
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
fn deleting_requirement_removes_empty_agent_session_and_execution() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "会被删除的测试需求"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "requirement_id": req_id,
            "idempotency_key": "req-clean-session",
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id");
    let deleted = call_ok(
        &wb,
        &host,
        "wb_requirements_delete",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert_eq!(deleted["deleted"], json!(req_id));
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_delete" && arguments["session_id"] == json!(session_id)
    }));
    let gone = call_err(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "execution_id": execution_id}),
    );
    assert!(gone.contains("执行记录") || gone.contains("不存在"), "{gone}");
}

#[test]
fn requirement_implement_scopes_effort_and_completion_check_actions() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "多需求测试需求"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let second = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "被阻塞需求"}),
    );
    let second_id = second["requirement"]["id"].as_str().expect("second id").to_string();
    call_ok(
        &wb,
        &host,
        "wb_requirements_update",
        json!({"project_id": "p1", "requirement_id": second_id, "blocked_by": [req_id]}),
    );
    let blocked = call_err(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": second_id}),
    );
    assert!(blocked.contains("阻塞"), "{blocked}");

    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    let effort = implemented["effort"].as_str().expect("effort").to_string();
    assert_eq!(effort, format!("demo-app-{req_id}"));
    let start = host.starts.lock().unwrap().last().cloned().expect("started run");
    assert_eq!(start["input"]["requirement_id"], json!(req_id));
    assert_eq!(start["input"]["effort"], json!(effort));
    let snapshot = tracker.state.lock().unwrap().snapshot.clone();
    let row = snapshot["efforts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["slug"] == json!(effort))
        .expect("effort row");
    assert!(row["map"].is_object());
    assert!(row["spec"].is_object());
    let mode = call_ok(
        &wb,
        &host,
        "wb_requirement_mode",
        json!({"project_id": "p1", "requirement_id": req_id, "effort": effort}),
    );
    assert_eq!(mode["effort"], json!(effort));
    assert_eq!(mode["requirement_id"], json!(req_id));
    let deck = call_ok(
        &wb,
        &host,
        "wb_requirements_deck_detail",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert_eq!(deck["available"], json!(true));
    assert_eq!(deck["effort"], json!(effort));
    assert!(deck["map"].is_object());
    assert!(deck["spec"].is_object());

    tracker
        .issue_create(json!({"effort": effort, "kind": "spec-ticket", "title": "修复"}))
        .expect("fake ticket create");
    let check_open = call_ok(
        &wb,
        &host,
        "wb_completion_check",
        json!({"project_id": "p1", "requirement_id": req_id, "effort": effort}),
    );
    assert_eq!(check_open["action"], json!("continue_dev"));
    let mut done = snapshot;
    done["efforts"][0]["spec"]["status"] = json!("closed");
    tracker.set_snapshot(done);
    let check_done = call_ok(
        &wb,
        &host,
        "wb_completion_check",
        json!({"project_id": "p1", "requirement_id": req_id, "effort": effort}),
    );
    assert_eq!(check_done["action"], json!("done"));
    tracker.set_snapshot(json!({"efforts": []}));
    let err = call_err(
        &wb,
        &host,
        "wb_completion_check",
        json!({"project_id": "p1", "requirement_id": req_id, "effort": effort}),
    );
    assert!(err.contains("effort"), "{err}");
}

#[test]
fn approval_shows_real_tool_and_syncs_direct_agent_approval() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "approval-context");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let tool_call_id = "call-approval-1";
    agent.state.lock().unwrap().pending.push(json!({
        "session_id": session_id,
        "tool_call_id": tool_call_id,
        "tool_name": "tools_call",
        "arguments": {
            "name": "webxui.wb_artifact_put",
            "arguments": {"kind": "spec", "body": "内容"}
        },
        "requires_write": true,
        "permission": "write",
    }));
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_approval_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let decision_id = checked["results"][0]["decision_id"]
        .as_str()
        .expect("decision id")
        .to_string();
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("approval decision");
    assert_eq!(decision["tool_target"], json!("webxui.wb_artifact_put"));
    assert!(decision["question"]
        .as_str()
        .unwrap()
        .contains("webxui.wb_artifact_put"));
    assert!(decision["tool_arguments_summary"]
        .as_str()
        .unwrap()
        .contains("\"kind\""));

    // 模拟直接在 agent 界面批准：pending 消失，agent 审计里留下 approve。
    {
        let mut state = agent.state.lock().unwrap();
        state
            .pending
            .retain(|row| row["tool_call_id"] != json!(tool_call_id));
        state.audit.push(json!({
            "tool_call_id": tool_call_id,
            "tool_name": "tools_call",
            "decision": "approve",
        }));
    }
    let listed_again = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let resolved = listed_again["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("resolved decision");
    assert_eq!(resolved["status"], json!("resolved"));
    assert_eq!(resolved["answer"]["value"], json!("approve"));
}

#[test]
fn decisions_list_recovers_missed_approval_request_event() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "missed-approval-event");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.state.lock().unwrap().pending.push(json!({
        "session_id": session_id,
        "tool_call_id": "call-missed",
        "tool_name": "exec",
        "arguments": {"argv": ["cmd.exe", "/c", "dir"]},
        "requires_write": true,
        "permission": "write",
    }));
    // 模拟 requested 事件丢失：没有触发 approval_event，只刷新待办。
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decisions = listed["decisions"].as_array().expect("decisions");
    assert!(decisions.iter().any(|row| {
        row["source"] == json!("agent.approval")
            && row["links"]["tool_call_id"] == json!("call-missed")
            && row["status"] == json!("pending")
    }));
}

#[test]
fn failed_flow_error_surfaces_and_implement_retries_from_spec() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "失败后重试"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    let effort = implemented["effort"].as_str().expect("effort").to_string();
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-fail",
        "status": "failed",
        "started_at": "2026-01-01T00:00:00Z",
    }));
    host.run_views.lock().unwrap().insert(
        "run-fail".to_string(),
        json!({
            "run_id": "run-fail",
            "status": "failed",
            "started_at": "2026-01-01T00:00:00Z",
            "finished_at": "2026-01-01T00:00:01Z",
            "input": {
                "project_id": "p1",
                "requirement_id": req_id,
                "effort": effort,
                "start_stage": "requirement"
            },
            "error": {"class": "implementation_error", "detail": "提示词渲染失败"}
        }),
    );
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let row = &listed["requirements"][0];
    assert_eq!(row["status"], json!("stopped_failed"));
    assert_eq!(row["flow_error"]["message"], json!("提示词渲染失败"));
    assert_eq!(row["flow_active"], json!(false));
    let retried = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert_eq!(retried["retry"], json!(true));
    // 没有 G1/G2（没有原型确认快照）时绝不能从 spec 跳过需求与门禁。
    assert_eq!(retried["start_stage"], json!("requirement"));
    let start = host.starts.lock().unwrap().last().cloned().expect("retry run");
    assert_eq!(start["input"]["start_stage"], json!("requirement"));
    assert_eq!(start["input"]["effort"], json!(effort));
    assert_eq!(start["input"]["requirement_id"], json!(req_id));
}

#[test]
fn cancelled_flow_error_surfaces_as_stopped_failed() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "取消后应可见"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    let effort = implemented["effort"].as_str().expect("effort").to_string();
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-cancel",
        "status": "cancelled",
        "started_at": "2026-01-01T00:00:00Z",
    }));
    host.run_views.lock().unwrap().insert(
        "run-cancel".to_string(),
        json!({
            "run_id": "run-cancel",
            "status": "cancelled",
            "started_at": "2026-01-01T00:00:00Z",
            "finished_at": "2026-01-01T00:00:01Z",
            "input": {
                "project_id": "p1",
                "requirement_id": req_id,
                "effort": effort,
                "start_stage": "requirement"
            }
        }),
    );
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let row = &listed["requirements"][0];
    assert_eq!(row["status"], json!("stopped_failed"));
    assert_eq!(row["flow_error"]["status"], json!("cancelled"));
    assert_eq!(row["flow_error"]["message"], json!("流程已取消"));
    assert_eq!(row["flow_error"]["stop_source"], json!("flow"));
    assert_eq!(row["flow_active"], json!(false));
    assert_eq!(row["flow_run"]["run_id"], json!("run-cancel"));
    assert_eq!(row["flow_run"]["steps"].as_array().map(Vec::len), Some(7));
}

#[test]
fn agent_interrupted_cancel_and_manual_cancel_reasons_reach_requirement() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "agent 中断原因"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    let effort = implemented["effort"].as_str().expect("effort").to_string();
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "run_id": "run-int",
            "requirement_id": req_id,
            "effort": effort,
            "idempotency_key": "run-int-requirement"
        }),
    );
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    super::stop::handle_turn_interrupted(
        &wb,
        &json!({"session_id": session_id, "turn_id": "turn-1"}),
    )
    .expect("interrupted");
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-int",
        "status": "cancelled",
        "started_at": "2026-01-01T00:00:00Z",
    }));
    host.run_views.lock().unwrap().insert(
        "run-int".to_string(),
        json!({
            "run_id": "run-int",
            "status": "cancelled",
            "started_at": "2026-01-01T00:00:00Z",
            "finished_at": "2026-01-01T00:00:01Z",
            "error": {"class": "cancelled", "detail": "agent 回合中断"},
            "input": {
                "project_id": "p1",
                "requirement_id": req_id,
                "effort": effort,
                "start_stage": "requirement"
            }
        }),
    );
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let row = &listed["requirements"][0];
    assert_eq!(row["status"], json!("stopped_failed"));
    assert_eq!(row["flow_error"]["status"], json!("cancelled"));
    assert_eq!(row["flow_error"]["message"], json!("agent 回合中断"));
    assert_eq!(row["flow_error"]["stop_source"], json!("agent"));

    host.runs.lock().unwrap().push(json!({
        "run_id": "run-manual",
        "status": "cancelled",
        "started_at": "2026-01-01T00:00:02Z",
    }));
    host.run_views.lock().unwrap().insert(
        "run-manual".to_string(),
        json!({
            "run_id": "run-manual",
            "status": "cancelled",
            "started_at": "2026-01-01T00:00:02Z",
            "finished_at": "2026-01-01T00:00:03Z",
            "error": {"class": "cancelled", "detail": "用户取消"},
            "input": {
                "project_id": "p1",
                "requirement_id": req_id,
                "effort": effort,
                "start_stage": "requirement"
            }
        }),
    );
    let listed = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let row = &listed["requirements"][0];
    assert_eq!(row["flow_error"]["message"], json!("流程已取消：用户取消"));
    assert_eq!(row["flow_error"]["stop_source"], json!("flow"));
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
    assert_eq!(pages[0]["status"], json!("draft"));
    assert_eq!(pages[1]["name"], json!("menu"));
    assert_eq!(listed["confirmed"], json!(false));
    assert_eq!(listed["draft"], json!(true));

    // 模拟 G2 源码基线确认（截图 + hash + commit）后状态变为 confirmed。
    let hash = super::source_baseline::page_source_hash(&workspace).unwrap();
    let shot = workspace.join(".workbench/prototype-screenshots/home-1280x900.png");
    fs::create_dir_all(shot.parent().unwrap()).unwrap();
    fs::write(&shot, b"\x89PNG\r\n\x1a\nfake").unwrap();
    let screenshots = vec![
        json!({
            "page": "home",
            "route": "#/home",
            "viewport": {"name": "desktop", "width": 1280, "height": 900},
            "screenshot": ".workbench/prototype-screenshots/home-1280x900.png",
        }),
        json!({
            "page": "menu",
            "route": "#/menu",
            "viewport": {"name": "desktop", "width": 1280, "height": 900},
            "screenshot": ".workbench/prototype-screenshots/home-1280x900.png",
        }),
    ];
    let pages = super::source_baseline::pages(&workspace).unwrap();
    super::source_baseline::write_confirmation(&workspace, "p1", &hash, "abc123", &pages, &screenshots)
        .unwrap();
    let confirmed = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(confirmed["confirmed"], json!(true));
    assert_eq!(confirmed["pages"][0]["status"], json!("confirmed"));

    fs::write(
        workspace.join("webxui").join("pages").join("menu.svelte"),
        "<main data-wx-id=\"menu-main\">菜单 v2</main>\n",
    )
    .unwrap();
    let draft = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(draft["confirmed"], json!(false));
    assert_eq!(draft["pages"][0]["status"], json!("draft"));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn requirement_prototype_pages_confirm_independently_and_auto_g2_on_last_page() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    assert!(!workspace.join("webxui").join("pages").join("home.svelte").exists());
    let first = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "需求 A"}),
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
    let requirement_b = second["requirement"]["id"]
        .as_str()
        .expect("requirement B")
        .to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort_a = super::requirements::assign_effort(&paths, &project, &requirement_a)
        .expect("effort A");
    let effort_b = super::requirements::assign_effort(&paths, &project, &requirement_b)
        .expect("effort B");
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-a",
        "status": "paused"
    }));
    host.run_views.lock().unwrap().insert(
        "run-a".to_string(),
        json!({
            "run_id": "run-a",
            "status": "paused",
            "pause_reason": "wait",
            "pause_node": "proto_edit_wait",
            "input": {
                "project_id": "p1",
                "requirement_id": requirement_a,
                "effort": effort_a
            },
            "nodes": {"proto_edit_wait": {"state": "started"}}
        }),
    );
    for (name, requirement_id) in [
        ("a-home", &requirement_a),
        ("a-detail", &requirement_a),
        ("b-home", &requirement_b),
    ] {
        call_ok(
            &wb,
            &host,
            "wb_prototype_page_save",
            json!({
                "project_id": "p1",
                "requirement_id": requirement_id,
                "page": {
                    "name": name,
                    "title": name,
                    "source": format!("<main data-wx-id=\"root\">{name}</main>")
                }
            }),
        );
    }
    let write_shot = |name: &str| {
        let relative = format!(".workbench/prototype-screenshots/{name}-1280x900.png");
        let path = workspace.join(&relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"\x89PNG\r\n\x1a\nfake").unwrap();
        relative
    };
    let a_home_shot = write_shot("a-home");
    // 测试绕过实际 Vite 构建，但走同一逐页确认/自动 G2 核心。
    let first_result = super::source_baseline::confirm_page_with_screenshot(
        &wb,
        &host,
        &paths,
        "p1",
        "a-home",
        &a_home_shot,
    )
    .expect("confirm A page 1");
    assert_eq!(first_result["g2_confirmed"], json!(false), "{first_result}");
    assert!(first_result["pageSourceHash"].as_str().is_some());
    let confirmation_a = workspace
        .join(".workbench")
        .join("prototype-confirmations")
        .join(format!("{requirement_a}.json"));
    assert!(!confirmation_a.exists());
    assert!(host.signals.lock().unwrap().is_empty());

    let a_detail_shot = write_shot("a-detail");
    let second_result = super::source_baseline::confirm_page_with_screenshot(
        &wb,
        &host,
        &paths,
        "p1",
        "a-detail",
        &a_detail_shot,
    )
    .expect("confirm A page 2");
    assert_eq!(second_result["g2_confirmed"], json!(true), "{second_result}");
    assert_eq!(second_result["g2_created"], json!(true), "{second_result}");
    assert!(confirmation_a.exists());
    let before_b = fs::read(&confirmation_a).unwrap();
    let signals = host.signals.lock().unwrap().clone();
    assert!(signals.iter().any(|signal| {
        signal["id"] == json!("run-a")
            && signal["signal"] == json!("prototype.confirmed")
            && signal["payload"]["requirement_id"] == json!(requirement_a)
    }), "{signals:?}");

    let b_shot = write_shot("b-home");
    let b_result = super::source_baseline::confirm_page_with_screenshot(
        &wb,
        &host,
        &paths,
        "p1",
        "b-home",
        &b_shot,
    )
    .expect("confirm B page");
    assert_eq!(b_result["g2_confirmed"], json!(true), "{b_result}");
    assert_eq!(fs::read(&confirmation_a).unwrap(), before_b);

    let listed = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1", "requirement_id": requirement_a}),
    );
    let pages = listed["pages"].as_array().expect("A pages");
    assert_eq!(pages.len(), 2, "{listed}");
    assert_eq!(listed["confirmed"], json!(true));
    assert!(pages.iter().all(|page| page["requirement_id"] == json!(requirement_a)));
    assert!(pages.iter().all(|page| page["confirmed"] == json!(true)));

    let requirements = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let rows = requirements["requirements"].as_array().expect("requirements");
    assert!(rows
        .iter()
        .find(|row| row["id"] == json!(requirement_a))
        .is_some_and(|row| row["prototype_confirmed"] == json!(true)));
    assert!(rows
        .iter()
        .find(|row| row["id"] == json!(requirement_b))
        .is_some_and(|row| row["prototype_confirmed"] == json!(true)));

    // 另一个需求的页面内容变化不应改变 A 需求的确认 hash/快照。
    fs::write(
        workspace.join("webxui").join("pages").join("b-home.svelte"),
        "<main data-wx-id=\"root\">B changed</main>",
    )
    .unwrap();
    let listed_again = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1", "requirement_id": requirement_a}),
    );
    assert!(listed_again["pages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|page| page["confirmed"] == json!(true)));
    assert_eq!(fs::read(&confirmation_a).unwrap(), before_b);

    let rejected = call_err(
        &wb,
        &host,
        "wb_prototype_page_save",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_a,
            "page": {"name": "a-extra", "title": "extra", "source": "<main data-wx-id=\"root\">extra</main>"}
        }),
    );
    assert!(rejected.contains("原型确认"), "{rejected}");

    let _ = effort_b;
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
        "status": "paused"
    }));
    host.run_views.lock().unwrap().insert(
        "run-a".to_string(),
        json!({
            "run_id": "run-a",
            "status": "paused",
            "pause_reason": "wait",
            "pause_node": "proto_edit_wait",
            "input": {"project_id": "p1", "requirement_id": requirement_a, "effort": effort_a},
            "nodes": {"proto_edit_wait": {"state": "started"}}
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
fn prototype_confirmation_has_no_standalone_submit_capability() {
    let manifest: Value = serde_json::from_str(include_str!("../../package/manifest.json"))
        .expect("manifest json");
    let names: Vec<&str> = manifest["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .filter_map(|capability| capability["name"].as_str())
        .collect();
    assert!(!names.contains(&"wb_prototype_submit"), "{names:?}");
    assert!(!names.contains(&"wb_prototype_source_confirm"), "{names:?}");
    assert!(names.contains(&"wb_prototype_page_confirm"), "{names:?}");
}

#[test]
fn legacy_project_confirmation_migrates_to_single_requirement() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    fs::write(
        workspace.join("webxui").join("pages").join("home.svelte"),
        "<main data-wx-id=\"home-main\">首页</main>\n",
    )
    .unwrap();
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "旧项目迁移"}),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let project = store::project(&paths, "p1").expect("project");
    let _ = super::requirements::assign_effort(&paths, &project, &requirement_id);
    let hash = super::source_baseline::page_source_hash(&workspace).unwrap();
    let pages = super::source_baseline::pages(&workspace).unwrap();
    let shot = workspace.join(".workbench/prototype-screenshots/home-1280x900.png");
    fs::create_dir_all(shot.parent().unwrap()).unwrap();
    fs::write(&shot, b"\x89PNG\r\n\x1a\nfake").unwrap();
    let screenshots = vec![json!({
        "page": "home",
        "route": "#/home",
        "viewport": {"name": "desktop", "width": 1280, "height": 900},
        "screenshot": ".workbench/prototype-screenshots/home-1280x900.png",
    })];
    super::source_baseline::write_confirmation(
        &workspace,
        "p1",
        &hash,
        "legacy-commit",
        &pages,
        &screenshots,
    )
    .unwrap();

    let listed = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(listed["confirmed"], json!(true), "{listed}");
    assert_eq!(listed["pages"][0]["requirement_id"], json!(requirement_id));
    let migrated = workspace
        .join(".workbench")
        .join("prototype-confirmations")
        .join(format!("{requirement_id}.json"));
    assert!(migrated.is_file());
    let requirements = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    assert_eq!(
        requirements["requirements"][0]["prototype_confirmed"],
        json!(true)
    );

    fs::write(
        workspace
            .join("webxui")
            .join("pages")
            .join("home.svelte"),
        "<main data-wx-id=\"root\">开发阶段修改</main>",
    )
    .unwrap();
    let after_edit = call_ok(
        &wb,
        &host,
        "wb_prototype_pages_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(after_edit["confirmed"], json!(true), "{after_edit}");
    assert_eq!(after_edit["pages"][0]["confirmed"], json!(false));
    let requirements = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    assert_eq!(
        requirements["requirements"][0]["prototype_confirmed"],
        json!(true)
    );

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
fn work_items_create_aggregate_and_manual_implement() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(json!({"efforts": []}));
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");

    let bug = call_ok(
        &wb,
        &host,
        "wb_work_item_create",
        json!({"project_id": "p1", "kind": "bug", "title": "登录失败", "body": "复现步骤"}),
    );
    assert_eq!(bug["effort"], json!("demo-app-unassigned"));
    let ticket = call_ok(
        &wb,
        &host,
        "wb_work_item_create",
        json!({"project_id": "p1", "kind": "ticket", "title": "实现筛选"}),
    );
    assert_eq!(ticket["effort"], json!("demo-app-unassigned"));
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let rows = listed["tickets"].as_array().expect("tickets");
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row["kind"] == json!("bug") && row["unassigned"] == json!(true)));
    assert!(rows.iter().any(|row| row["kind"] == json!("ticket") && row["ready"] == json!(true)));

    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "title": "带票需求", "body": "需求正文"}),
    );
    let requirement_id = requirement["requirement"]["id"].as_str().unwrap().to_string();
    call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": requirement_id}),
    );
    let linked = call_ok(
        &wb,
        &host,
        "wb_work_item_create",
        json!({"project_id": "p1", "kind": "ticket", "title": "关联需求的票", "requirement_id": requirement_id}),
    );
    assert_eq!(linked["effort"], json!(format!("demo-app-{requirement_id}")));
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    assert!(listed["tickets"].as_array().unwrap().iter().any(|row| {
        row["title"] == json!("关联需求的票") && row["requirement_id"] == json!(requirement_id)
    }));

    let ticket_id = ticket["created"]["key"].as_str().expect("ticket key").to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({
            "project_id": "p1",
            "ticket_id": ticket_id,
            "effort": "demo-app-unassigned",
        }),
    );
    assert_eq!(implemented["dispatched"], json!(true));
    assert_eq!(agent.calls().iter().filter(|(name, _)| name == "chat").count(), 1);
    let again = call_err(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({
            "project_id": "p1",
            "ticket_id": ticket_id,
            "effort": "demo-app-unassigned",
        }),
    );
    assert!(again.contains("不能手动实施"), "{again}");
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
fn project_delete_cleans_agent_execution_records_and_sessions() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "delete-agent-cleanup");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_running(&session_id, false);
    let deleted = call_ok(
        &wb,
        &host,
        "wb_project_delete",
        json!({"project_id": "p1"}),
    );
    assert_eq!(deleted["agent_cleanup"]["executions"], json!(1));
    assert_eq!(deleted["agent_cleanup"]["sessions"], json!([session_id]));
    let calls = agent.calls();
    assert!(calls.iter().any(|(capability, _)| capability == "session_delete"));
    assert!(calls.iter().any(|(capability, _)| capability == "project_delete"));
    let executions = paths.data.join("workbench").join("executions");
    let remaining = std::fs::read_dir(&executions)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json"))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(remaining, 0);
}

#[test]
fn headless_project_skips_prototype_and_allows_empty_release() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("headless-workspace");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-headless",
            "workspace": workspace.to_string_lossy(),
            "title": "Headless App",
            "kind": "complex",
            "headless": true,
        }),
    );
    assert_eq!(created["project"]["headless"], json!(true));
    assert!(!workspace.join("webxui").exists());
    let manifest: Value =
        serde_json::from_slice(&fs::read(workspace.join("package/manifest.json")).unwrap())
            .unwrap();
    assert!(manifest.get("ui").is_none(), "{manifest}");
    assert!(!workspace.join("webxui").join("pages").join("home.svelte").exists());
    let rejected_save = call_err(
        &wb,
        &host,
        "wb_prototype_page_save",
        json!({
            "project_id": "p-headless",
            "page": {
                "name": "home",
                "title": "首页",
                "source": "<main data-wx-id=\"root\">首页</main>\n"
            }
        }),
    );
    assert!(rejected_save.contains("无页面"), "{rejected_save}");
    assert!(!workspace.join("webxui").join("pages").join("home.svelte").exists());
    let route = call_ok(
        &wb,
        &host,
        "wb_requirement_route",
        json!({"project_id": "p-headless"}),
    );
    assert_eq!(route["next"], json!("spec"));
    assert_eq!(route["headless"], json!(true));
    let rejected = call_err(
        &wb,
        &host,
        "wb_prototype_page_confirm",
        json!({"project_id": "p-headless", "name": "home"}),
    );
    assert!(rejected.contains("无页面"), "{rejected}");
    let release = call_ok(
        &wb,
        &host,
        "wb_release_prepare",
        json!({"project_id": "p-headless"}),
    );
    assert_eq!(release["tickets"]["open_count"], json!(0));
    assert_eq!(release["packaging"], json!("standard"));
    let renamed = call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p-headless", "title": "Headless App 2", "headless": false}),
    );
    assert_eq!(renamed["project"]["headless"], json!(false));
    let route_web = call_ok(
        &wb,
        &host,
        "wb_requirement_route",
        json!({"project_id": "p-headless"}),
    );
    assert_eq!(route_web["next"], json!("prototype"));
}

#[test]
fn self_hosted_ui_project_skips_prototype_but_keeps_ui_manifest_and_payload() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("self-ui-workspace");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-self-ui",
            "workspace": workspace.to_string_lossy(),
            "title": "Self UI App",
            "kind": "complex",
            "headless": false,
        }),
    );
    assert_eq!(created["project"]["headless"], json!(false));
    assert_eq!(created["project"]["self_hosted_ui"], json!(false));
    fs::create_dir_all(workspace.join("package/payload/web")).unwrap();
    fs::write(
        workspace.join("package/payload/web/index.html"),
        "<!doctype html><title>WebASM</title>",
    )
    .unwrap();
    let manifest_path = workspace.join("package/manifest.json");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["ui"] = json!({"type": "web", "entry": "index.html"});
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let renamed = call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({
            "project_id": "p-self-ui",
            "title": "Self UI App",
            "headless": false,
            "self_hosted_ui": true
        }),
    );
    assert_eq!(renamed["project"]["self_hosted_ui"], json!(true));
    assert_eq!(renamed["project"]["headless"], json!(false));
    let meta: Value = serde_json::from_slice(
        &fs::read(workspace.join(".workbench/project.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(meta["self_hosted_ui"], json!(true));
    assert_eq!(meta["headless"], json!(false));
    assert!(
        workspace.join("package/payload/web/index.html").is_file(),
        "切换自带 UI 不能删除 payload"
    );

    let route = call_ok(
        &wb,
        &host,
        "wb_requirement_route",
        json!({"project_id": "p-self-ui"}),
    );
    assert_eq!(route["next"], json!("spec"));
    assert_eq!(route["headless"], json!(false));
    assert_eq!(route["self_hosted_ui"], json!(true));
    let progress = call_ok(
        &wb,
        &host,
        "wb_progress_get",
        json!({"project_id": "p-self-ui"}),
    );
    assert_eq!(progress["artifacts"]["prototype"], json!(true));
    let rejected_save = call_err(
        &wb,
        &host,
        "wb_prototype_page_save",
        json!({
            "project_id": "p-self-ui",
            "page": {
                "name": "home",
                "title": "首页",
                "source": "<main data-wx-id=\"root\">首页</main>\n"
            }
        }),
    );
    assert!(rejected_save.contains("自带 UI"), "{rejected_save}");
    let conflict = call_err(
        &wb,
        &host,
        "wb_project_rename",
        json!({
            "project_id": "p-self-ui",
            "title": "Self UI App",
            "headless": true,
            "self_hosted_ui": true
        }),
    );
    assert!(conflict.contains("不能同时开启"), "{conflict}");
    let conflict_workspace = temp_dir("self-ui-conflict");
    let create_conflict = call_err(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-self-ui-conflict",
            "workspace": conflict_workspace.to_string_lossy(),
            "title": "Conflict",
            "kind": "complex",
            "headless": true,
            "self_hosted_ui": true
        }),
    );
    assert!(create_conflict.contains("不能同时开启"), "{create_conflict}");
    let _ = fs::remove_dir_all(&conflict_workspace);
    let manifest_after: Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(manifest_after["ui"]["entry"], json!("index.html"));
    let renamed_off = call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({
            "project_id": "p-self-ui",
            "title": "Self UI App",
            "self_hosted_ui": false
        }),
    );
    assert_eq!(renamed_off["project"]["self_hosted_ui"], json!(false));
    let simple_workspace = temp_dir("self-ui-simple-workspace");
    call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-self-ui-simple",
            "workspace": simple_workspace.to_string_lossy(),
            "title": "Simple",
            "kind": "simple"
        }),
    );
    let simple_conflict = call_err(
        &wb,
        &host,
        "wb_project_rename",
        json!({
            "project_id": "p-self-ui-simple",
            "title": "Simple",
            "self_hosted_ui": true
        }),
    );
    assert!(simple_conflict.contains("只适用于复杂项目"), "{simple_conflict}");
    let _ = fs::remove_dir_all(&simple_workspace);
    let route_back = call_ok(
        &wb,
        &host,
        "wb_requirement_route",
        json!({"project_id": "p-self-ui"}),
    );
    assert_eq!(route_back["next"], json!("prototype"));
    let _ = fs::remove_dir_all(&workspace);
}

#[test]
fn project_templates_catalog_lists_frontends_backends_and_defaults() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let catalog = call_ok(&wb, &host, "wb_project_templates", json!({}));
    assert_eq!(catalog["defaults"]["frontend"], json!("svelte"));
    assert_eq!(catalog["defaults"]["backend"], json!("rust"));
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
fn headless_g1_decision_label_matches_spec_route() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "headless": true}),
    );
    let opened = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认需求与规格（G1）",
            "options": [
                {"id": "approve", "label": "确认，进入原型"},
                {"id": "rework", "label": "退回修改需求"}
            ],
            "allow_free_text": true,
            "source": "flow.on_pause",
            "gate": "G1"
        }),
    );
    let id = opened["decision"]["id"]
        .as_str()
        .expect("decision id")
        .to_string();
    assert_eq!(
        opened["decision"]["options"][0]["label"],
        json!("确认，进入规格复核")
    );
    assert_eq!(
        opened["decision"]["options"][1]["label"],
        json!("退回修改需求")
    );

    // Simulate an existing pending decision written with the legacy pageful label.
    let project = store::project(&paths, "p1").expect("project");
    let path = store::scratch_dir(&project)
        .join("decisions")
        .join(format!("{id}.json"));
    let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    raw["options"][0]["label"] = json!("确认，进入原型");
    fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    let listed = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1"}),
    );
    let row = listed["decisions"]
        .as_array()
        .expect("decisions")
        .iter()
        .find(|row| row["id"] == json!(id))
        .expect("listed decision");
    assert_eq!(row["options"][0]["label"], json!("确认，进入规格复核"));
    let got = call_ok(
        &wb,
        &host,
        "wb_decisions_get",
        json!({"project_id": "p1", "id": id}),
    );
    assert_eq!(
        got["decision"]["options"][0]["label"],
        json!("确认，进入规格复核")
    );

    // Resolved G1 history uses the same label mapping for options and answer.label.
    raw["status"] = json!("resolved");
    raw["answer"] = json!({"label": "确认，进入原型", "value": "approve"});
    fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    let listed = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1"}),
    );
    let row = listed["decisions"]
        .as_array()
        .expect("decisions")
        .iter()
        .find(|row| row["id"] == json!(id))
        .expect("listed decision");
    assert_eq!(row["options"][0]["label"], json!("确认，进入规格复核"));
    assert_eq!(
        row["answer"]["label"],
        json!("确认，进入规格复核")
    );
    assert_eq!(row["answer"]["value"], json!("approve"));

    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "headless": false}),
    );
    let listed = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1"}),
    );
    let row = listed["decisions"]
        .as_array()
        .expect("decisions")
        .iter()
        .find(|row| row["id"] == json!(id))
        .expect("listed decision");
    assert_eq!(row["options"][0]["label"], json!("确认，进入原型"));
    assert_eq!(row["answer"]["label"], json!("确认，进入原型"));
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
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
fn simple_projects_can_upgrade_once_to_complex() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (created, _workspace) = create_project(&wb, &host, "simple");
    assert_eq!(created["project"]["kind"], json!("simple"));
    assert_eq!(created["revision"], Value::Null);
    let err = call_err(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "x"}),
    );
    assert!(err.contains("simple"), "{err}");
    let upgraded = call_ok(&wb, &host, "wb_project_upgrade", json!({"project_id": "p1"}));
    assert_eq!(upgraded["upgraded"], json!(true));
    assert_eq!(upgraded["project"]["kind"], json!("complex"));
    let again = call_ok(&wb, &host, "wb_project_upgrade", json!({"project_id": "p1"}));
    assert_eq!(again["upgraded"], json!(false));
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "升级后可写"}),
    );
}

#[test]
fn pipeline_start_starts_requirement_once_and_skips_active_run() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let started = call_ok(
        &wb,
        &host,
        "wb_pipeline_start",
        json!({"project_id": "p1", "requirement_id": "req-0009", "effort": "test-req-0009"}),
    );
    assert_eq!(started["started"], json!(true), "{started}");
    assert_eq!(started["start_stage"], json!("requirement"));
    assert_eq!(host.starts.lock().unwrap().len(), 1);
    let first_call = host.starts.lock().unwrap().last().cloned().expect("start call");
    assert_eq!(
        first_call["flow"],
        json!("webxui.workbench.pipeline"),
        "{first_call}"
    );
    assert_eq!(
        first_call["input"]["project_id"],
        json!("p1"),
        "{first_call}"
    );
    assert_eq!(
        first_call["input"]["start_stage"],
        json!("requirement"),
        "{first_call}"
    );
    assert_eq!(
        first_call["input"]["requirement_id"],
        json!("req-0009"),
        "{first_call}"
    );
    assert_eq!(
        first_call["input"]["effort"],
        json!("test-req-0009"),
        "{first_call}"
    );

    host.runs.lock().unwrap().push(json!({
        "run_id": "run-active",
        "status": "paused",
    }));
    host.run_views.lock().unwrap().insert(
        "run-active".to_string(),
        json!({
            "run_id": "run-active",
            "input": { "project_id": "p1" },
        }),
    );
    let again = call_ok(
        &wb,
        &host,
        "wb_pipeline_start",
        json!({"project_id": "p1"}),
    );
    assert_eq!(again["started"], json!(false), "{again}");
    assert_eq!(again["reason"], json!("active_run"), "{again}");
    assert_eq!(host.starts.lock().unwrap().len(), 1, "active run 不重复启动");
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
    state: Mutex<FakeAgentState>,
}

#[derive(Default)]
struct FakeAgentState {
    seq: u64,
    sessions: BTreeMap<String, Value>,
    pending: Vec<Value>,
    interactions: Vec<Value>,
    audit: Vec<Value>,
    calls: Vec<(String, Value)>,
    chat_calls: usize,
    fail_chat_on_call: usize,
    fail_retry_without_input: bool,
    fail_session_set_options: bool,
    session_status_error: Option<String>,
    session_status_override: Option<Value>,
    active: Option<String>,
}

impl FakeAgent {
    fn calls(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().calls.clone()
    }

    fn fail_session_set_options(&self, fail: bool) {
        self.state.lock().unwrap().fail_session_set_options = fail;
    }

    fn fail_session_status(&self, error: &str) {
        self.state.lock().unwrap().session_status_error = Some(error.to_string());
    }

    fn override_session_status(&self, value: Value) {
        self.state.lock().unwrap().session_status_override = Some(value);
    }

    fn add_manual_session(&self, session_id: &str) {
        self.state.lock().unwrap().sessions.insert(
            session_id.to_string(),
            json!({
                "session_id": session_id,
                "running": false,
                "title": "manual session"
            }),
        );
    }

    fn set_active_session(&self, session_id: &str) {
        self.state.lock().unwrap().active = Some(session_id.to_string());
    }

    fn push_pending(&self, session_id: &str, tool_call_id: &str, tool_name: &str, arguments: Value) {
        self.state.lock().unwrap().pending.push(json!({
            "session_id": session_id,
            "tool_call_id": tool_call_id,
            "tool_name": tool_name,
            "arguments": arguments,
            "requires_write": true,
            "permission": "write",
        }));
    }

    fn push_interaction_response(
        &self,
        session_id: &str,
        source_index: u64,
        interaction_id: &str,
        selected: &[&str],
    ) {
        self.push_interaction_response_details(
            session_id,
            source_index,
            interaction_id,
            selected,
            None,
        );
    }

    fn push_interaction_response_details(
        &self,
        session_id: &str,
        source_index: u64,
        interaction_id: &str,
        selected: &[&str],
        free_text: Option<&str>,
    ) {
        let mut state = self.state.lock().unwrap();
        let Some(session) = state.sessions.get_mut(session_id) else {
            return;
        };
        let messages = session
            .as_object_mut()
            .expect("session object")
            .entry("messages")
            .or_insert_with(|| json!([]));
        let mut response = json!({
            "role": "user",
            "content": "",
            "interaction_responses": [{
                "kind": "question",
                "interactionId": interaction_id,
                "sourceMessageIndex": source_index,
                "selected": selected,
            }],
        });
        if let Some(text) = free_text {
            response["interaction_responses"][0]["freeText"] = json!(text);
        }
        messages.as_array_mut().expect("messages").push(response);
    }

    fn push_interaction_response_free_text(
        &self,
        session_id: &str,
        source_index: u64,
        interaction_id: &str,
        free_text: &str,
    ) {
        self.push_interaction_response_details(
            session_id,
            source_index,
            interaction_id,
            &[],
            Some(free_text),
        );
    }

    fn push_interaction(&self, session_id: &str, interaction: Value) {
        let mut state = self.state.lock().unwrap();
        if let Some(session) = state.sessions.get_mut(session_id) {
            session["running"] = json!(false);
        }
        let mut row = interaction;
        row["session_id"] = json!(session_id);
        state.interactions.push(row);
    }

    fn set_session_messages(&self, session_id: &str, messages: Value) {
        let mut state = self.state.lock().unwrap();
        if let Some(session) = state.sessions.get_mut(session_id) {
            session["messages"] = messages;
        }
    }

    fn set_running(&self, session_id: &str, running: bool) {
        let mut state = self.state.lock().unwrap();
        if let Some(session) = state.sessions.get_mut(session_id) {
            session["running"] = json!(running);
        }
    }

    fn set_interrupted(&self, session_id: &str, interrupted: bool) {
        let mut state = self.state.lock().unwrap();
        if let Some(session) = state.sessions.get_mut(session_id) {
            session["running"] = json!(false);
            session["interrupted"] = json!(interrupted);
        }
    }

    /// 让第 `call` 次 chat 调用返回 agent 并发上限错误（1-based）；0 表示不注入。
    fn fail_chat_on_call(&self, call: usize) {
        self.state.lock().unwrap().fail_chat_on_call = call;
    }

    /// 模拟 Agent 历史中最后一条显示 prompt 为空（例如交互回答回合）。
    fn fail_retry_without_input(&self) {
        self.state.lock().unwrap().fail_retry_without_input = true;
    }
}

impl super::agent::AgentHost for FakeAgent {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap();
        state.calls.push((capability.to_string(), arguments.clone()));
        match capability {
            "project_open" => Ok(json!({
                "ok": true,
                "project": { "name": "fake-project", "path": arguments["path"] }
            })),
            "session_new" => {
                state.seq += 1;
                let id = format!("session-fake-{}", state.seq);
                state.sessions.insert(
                    id.clone(),
                    json!({
                        "session_id": id,
                        "running": true,
                        "title": arguments["title"]
                    }),
                );
                Ok(json!({ "ok": true, "session_id": id }))
            }
            "session_set_options" => {
                if state.fail_session_set_options {
                    return Err("fake session_set_options failure".to_string());
                }
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                if let Some(session) = state.sessions.get_mut(session_id) {
                    if let Some(auto_approve) = arguments.get("auto_approve") {
                        session["auto_approve"] = auto_approve.clone();
                    }
                }
                Ok(json!({
                    "ok": true,
                    "session_id": session_id,
                    "auto_approve": arguments.get("auto_approve").cloned().unwrap_or(Value::Null),
                }))
            }
            "state" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                let messages = state
                    .sessions
                    .get(session_id)
                    .and_then(|session| session.get("messages"))
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let total = messages.as_array().map(Vec::len).unwrap_or(0);
                Ok(json!({
                    "ok": true,
                    "messages": messages,
                    "messages_offset": 0,
                    "messages_total": total,
                }))
            }
            "session_status" => {
                if let Some(error) = state.session_status_error.clone() {
                    return Err(error);
                }
                if let Some(value) = state.session_status_override.clone() {
                    return Ok(value);
                }
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                let session = state
                    .sessions
                    .get(session_id)
                    .cloned()
                    .ok_or_else(|| format!("no session {session_id}"))?;
                Ok(json!({
                    "ok": true,
                    "session_id": session_id,
                    "running": session["running"],
                    "interrupted": session.get("interrupted").cloned().unwrap_or(json!(false)),
                }))
            }
            "pending_approvals" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                let rows: Vec<Value> = state
                    .pending
                    .iter()
                    .filter(|row| row["session_id"].as_str() == Some(session_id))
                    .cloned()
                    .collect();
                Ok(json!({ "ok": true, "session_id": session_id, "pending_approvals": rows }))
            }
            "session_audit" => Ok(json!({
                "ok": true,
                "session_id": arguments["session_id"],
                "entries": state.audit,
            })),
            "pending_interactions" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                let rows: Vec<Value> = state
                    .interactions
                    .iter()
                    .filter(|row| row["session_id"].as_str() == Some(session_id))
                    .cloned()
                    .collect();
                Ok(json!({ "ok": true, "pending_interactions": rows }))
            }
            "retry_turn" => {
                if state.fail_retry_without_input {
                    return Err(
                        "agent.retry_turn 失败：没有可重试的用户输入 (implementation_error, code -32000)"
                            .to_string(),
                    );
                }
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                if let Some(session) = state.sessions.get_mut(session_id) {
                    session["running"] = json!(true);
                }
                Ok(json!({ "ok": true, "accepted": true }))
            }
            "chat" => {
                state.chat_calls += 1;
                if state.fail_chat_on_call != 0 && state.chat_calls == state.fail_chat_on_call {
                    return Err("已达最大并发会话数（fake）".to_string());
                }
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                if let Some(responses) =
                    arguments.get("interaction_responses").and_then(Value::as_array)
                {
                    for response in responses {
                        let kind = response["kind"].as_str().unwrap_or("question");
                        let interaction_id = response["interactionId"].as_str().unwrap_or("");
                        let source_index = response["sourceMessageIndex"].as_u64().unwrap_or(0);
                        state.interactions.retain(|row| {
                            !(row["session_id"].as_str() == Some(session_id)
                                && row["kind"].as_str().unwrap_or("question") == kind
                                && row["interactionId"].as_str() == Some(interaction_id)
                                && row["sourceMessageIndex"].as_u64() == Some(source_index))
                        });
                    }
                    if let Some(session) = state.sessions.get_mut(session_id) {
                        session["running"] = json!(false);
                    }
                } else if let Some(session) = state.sessions.get_mut(session_id) {
                    session["running"] = json!(true);
                }
                Ok(json!({ "ok": true, "accepted": true }))
            }
            "session_view" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                let session = state
                    .sessions
                    .get(session_id)
                    .cloned()
                    .ok_or_else(|| format!("no session {session_id}"))?;
                let messages = session["messages"].as_array().cloned().unwrap_or_default();
                let total = session["messages_total"]
                    .as_u64()
                    .unwrap_or(messages.len() as u64);
                let offset = arguments["offset"].as_u64().unwrap_or(0) as usize;
                let start = offset.min(messages.len());
                let end = arguments["limit"]
                    .as_u64()
                    .map(|limit| (start + limit as usize).min(messages.len()))
                    .unwrap_or(messages.len());
                let messages = messages[start..end].to_vec();
                Ok(json!({
                    "ok": true,
                    "session_id": session_id,
                    "messages": messages,
                    "messages_total": total,
                    "messages_offset": start,
                }))
            }
            "session_switch" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                if !state.sessions.contains_key(session_id) {
                    return Err(format!("会话不存在：{session_id}"));
                }
                state.active = Some(session_id.to_string());
                Ok(json!({ "ok": true, "session_id": session_id }))
            }
            "session_archive" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                if state.active.as_deref() == Some(session_id) {
                    return Err("不能归档当前活动会话，请先切换到其他会话".to_string());
                }
                if state
                    .sessions
                    .get(session_id)
                    .is_some_and(|session| session["running"] == json!(true))
                {
                    return Err("当前会话正在运行，请先停止或等待完成".to_string());
                }
                if let Some(session) = state.sessions.get_mut(session_id) {
                    session["archived"] = json!(true);
                }
                Ok(json!({ "ok": true, "archived": session_id }))
            }
            "session_delete" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                state.sessions.remove(session_id);
                Ok(json!({ "ok": true, "deleted": session_id }))
            }
            "sessions_list" => {
                let sessions: Vec<Value> = state
                    .sessions
                    .iter()
                    .map(|(id, session)| {
                        json!({
                            "id": id,
                            "title": session["title"],
                            "project": "fake-project",
                            "running": session["running"],
                            "active": state.active.as_deref() == Some(id.as_str()),
                            "archived": session["archived"].as_bool().unwrap_or(false),
                            "workspace": "fake-workspace",
                        })
                    })
                    .collect();
                Ok(json!({ "ok": true, "sessions": sessions }))
            }
            "project_delete" => Ok(json!({ "ok": true, "deleted": true })),
            "status" => Ok(json!({ "ok": true, "model": "fake-model" })),
            "cancel" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                if let Some(session) = state.sessions.get_mut(session_id) {
                    session["running"] = json!(false);
                }
                state
                    .pending
                    .retain(|row| row["session_id"].as_str() != Some(session_id));
                state
                    .interactions
                    .retain(|row| row["session_id"].as_str() != Some(session_id));
                Ok(json!({ "ok": true, "cancelling": true, "session_id": session_id }))
            }
            "approve" => {
                let session_id = arguments["session_id"].as_str().unwrap_or("");
                let tool_call_id = arguments["tool_call_id"].as_str().unwrap_or("");
                state.pending.retain(|row| {
                    !(row["session_id"].as_str() == Some(session_id)
                        && row["tool_call_id"].as_str() == Some(tool_call_id))
                });
                let remaining = state
                    .pending
                    .iter()
                    .any(|row| row["session_id"].as_str() == Some(session_id));
                if !remaining {
                    if let Some(session) = state.sessions.get_mut(session_id) {
                        session["running"] = json!(false);
                    }
                }
                Ok(json!({ "ok": true, "approved": true }))
            }
            other => Err(format!("fake agent does not provide {other}")),
        }
    }
}

fn agent_workbench(paths: &Paths, agent: Arc<FakeAgent>) -> Workbench {
    Workbench::with_agent_tracker(paths, agent, Arc::new(FakeTracker::default()))
}

fn open_execution(wb: &Workbench, host: &FakeHost, key: &str) -> Value {
    call_ok(
        wb,
        host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "development",
            "ticket_id": "t1",
            "idempotency_key": key
        }),
    )
}

fn open_running_triage_execution(
    wb: &Workbench,
    host: &FakeHost,
    workspace: &std::path::Path,
    key: &str,
) -> (String, String) {
    let opened = call_ok(
        wb,
        host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "triage",
            "ticket_id": "1",
            "effort": "demo-app",
            "purpose": "缺陷分诊 1",
            "idempotency_key": key,
            "workspace": workspace.to_string_lossy(),
        }),
    );
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("triage execution")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("triage session")
        .to_string();
    let mut record = super::agent::load_execution(wb.paths(), &execution_id).expect("execution");
    record["status"] = json!("running");
    super::agent::save_execution(wb.paths(), &execution_id, &record).expect("save execution");
    (execution_id, session_id)
}

fn open_execution_with_session(
    wb: &Workbench,
    host: &FakeHost,
    project_id: &str,
    key: &str,
    session_id: &str,
) -> Value {
    call_ok(
        wb,
        host,
        "wb_agent_execution_open",
        json!({
            "project_id": project_id,
            "stage": "development",
            "idempotency_key": key,
            "session_id": session_id
        }),
    )
}

#[test]
fn agent_execution_open_creates_background_session_and_is_idempotent() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (created, workspace) = create_project(&wb, &host, "complex");
    assert_eq!(created["created"], json!(true));
    let opened = open_execution(&wb, &host, "dev-1");
    let execution = opened["execution"].clone();
    assert_eq!(opened["created"], json!(true));
    let session_id = execution["session_id"].as_str().expect("session id");
    assert!(session_id.starts_with("session-fake-"));
    let calls = agent.calls();
    assert!(calls.iter().any(|(cap, args)| cap == "project_open"
        && args["path"] == json!(workspace.to_string_lossy())));
    assert!(calls.iter().any(|(cap, args)| cap == "session_new"
        && args["project"] == json!("fake-project")
        && args["active"] == json!(false)
        && args["preset"] == json!("webxui")));
    let again = open_execution(&wb, &host, "dev-1");
    assert_eq!(again["created"], json!(false));
    assert_eq!(again["execution"]["session_id"], json!(session_id));
    let got = call_ok(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "session_id": session_id}),
    );
    assert_eq!(got["session_status"]["running"], json!(true));
    assert_eq!(got["pending_approvals"], json!([]));
}

#[test]
fn execution_open_titles_from_requirement_and_archives_previous_stage_session() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let _ = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({
            "project_id": "p1",
            "kind": "requirement",
            "content": "开发一个类似的todo系统",
        }),
    );
    let first = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "idempotency_key": "run-1-requirement",
        }),
    );
    let first_session = first["execution"]["session_id"]
        .as_str()
        .expect("first session")
        .to_string();
    let calls = agent.calls();
    assert!(calls.iter().any(|(capability, args)| {
        capability == "session_new"
            && args["title"] == json!("需求拆解 · 开发一个类似的todo系统")
    }));

    let second = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "idempotency_key": "run-2-requirement",
        }),
    );
    let second_session = second["execution"]["session_id"]
        .as_str()
        .expect("second session")
        .to_string();
    assert_ne!(first_session, second_session);
    let calls = agent.calls();
    assert!(calls.iter().any(|(capability, args)| {
        capability == "session_archive" && args["session_id"] == json!(first_session)
    }));
}

#[test]
fn agent_approval_rules_auto_approve_safe_and_bridge_risky_to_decisions() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let _ = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-2");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_pending(&session_id, "call-read", "read_file", json!({"path": "a.txt"}));
    agent.push_pending(&session_id, "call-write", "write_file", json!({"path": "src/lib.rs"}));
    agent.push_pending(
        &session_id,
        "call-outside",
        "write_file",
        json!({"path": "C:\\outside\\evil.txt"}),
    );
    agent.push_pending(&session_id, "call-cmd", "run_command", json!({"command": "rm -rf"}));
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_approval_check",
        json!({"project_id": "p1", "session_id": session_id, "apply": true}),
    );
    let results = checked["results"].as_array().expect("results");
    let action = |id: &str| {
        results
            .iter()
            .find(|row| row["tool_call_id"] == json!(id))
            .and_then(|row| row["action"].as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(action("call-read"), "auto_approved");
    assert_eq!(action("call-write"), "auto_approved");
    assert_eq!(action("call-outside"), "decision_pending");
    assert_eq!(action("call-cmd"), "decision_pending");
    let audit = checked["execution"]["approval_audit"]
        .as_array()
        .expect("audit");
    assert!(audit
        .iter()
        .any(|entry| entry["rule_id"] == json!("read_only_tool")));
    assert!(audit
        .iter()
        .any(|entry| entry["rule_id"] == json!("workspace_write")));
    let decisions_listed = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1", "status": "pending"}),
    );
    let decisions = decisions_listed["decisions"].as_array().expect("decisions");
    assert_eq!(decisions.len(), 2);
    let outside_id = decisions
        .iter()
        .find(|decision| decision["links"]["tool_call_id"] == json!("call-outside"))
        .and_then(|decision| decision["id"].as_str())
        .expect("outside decision")
        .to_string();
    assert!(decisions.iter().all(|decision| decision["links"]["session_id"] == json!(session_id)));

    // 再检查一次：已存在的 pending Decision 不重复建。
    let again = call_ok(
        &wb,
        &host,
        "wb_agent_approval_check",
        json!({"project_id": "p1", "session_id": session_id, "apply": true}),
    );
    let again_rows = again["results"].as_array().expect("results");
    assert_eq!(again_rows.len(), 2, "安全项已被批准移出待审批");
    assert_eq!(
        call_ok(
            &wb,
            &host,
            "wb_decisions_list",
            json!({"project_id": "p1", "status": "pending"})
        )["total"],
        json!(2),
        "危险审批不重复建 Decision"
    );

    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": outside_id, "answer": "deny", "source": "human"}),
    );
    let applied = call_ok(
        &wb,
        &host,
        "wb_agent_apply_decision",
        json!({"project_id": "p1", "decision_id": outside_id}),
    );
    assert_eq!(applied["agent"]["ok"], json!(true));
    let calls = agent.calls();
    assert!(calls.iter().any(|(cap, args)| cap == "approve"
        && args["session_id"] == json!(session_id)
        && args["tool_call_id"] == json!("call-outside")
        && args["decision"] == json!("deny")));
    let audit = applied["execution"]["approval_audit"]
        .as_array()
        .expect("audit");
    assert!(audit
        .iter()
        .any(|entry| entry["decision_id"] == json!(outside_id)
            && entry["decision"] == json!("deny")));
}

#[test]
fn approval_check_reuses_resolved_decision_while_agent_is_still_pending() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let _ = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-race");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_pending(
        &session_id,
        "call-race",
        "run_command",
        json!({"command": "rm -rf"}),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_approval_check",
        json!({"project_id": "p1", "session_id": session_id, "apply": true}),
    );
    let decision_id = checked["results"][0]["decision_id"]
        .as_str()
        .expect("decision id")
        .to_string();
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({
            "project_id": "p1",
            "id": decision_id,
            "answer": "approve",
            "source": "human",
        }),
    );
    assert_eq!(resolved["decision"]["status"], json!("resolved"));
    // 人工已批准，但 watch 还没把 approve 回写给 agent；下一轮检查不能再开一张。
    let again = call_ok(
        &wb,
        &host,
        "wb_agent_approval_check",
        json!({"project_id": "p1", "session_id": session_id, "apply": true}),
    );
    assert_eq!(again["results"][0]["action"], json!("decision_resolved"));
    assert_eq!(again["results"][0]["decision_id"], json!(decision_id));
    let listed = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(
        listed["decisions"].as_array().expect("decisions").len(),
        1,
        "同一 tool_call_id 只能有一张审批 Decision：{listed}"
    );
}

#[test]
fn agent_manual_approve_remember_expires_when_workspace_revision_changes() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-3");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_pending(&session_id, "call-manual", "run_command", json!({"command": "make"}));
    let approved = call_ok(
        &wb,
        &host,
        "wb_agent_approve",
        json!({
            "project_id": "p1",
            "session_id": session_id,
            "tool_call_id": "call-manual",
            "tool_name": "run_command",
            "decision": "approve",
            "remember": true,
            "rationale": "用户确认"
        }),
    );
    assert_eq!(approved["execution"]["remembered"].as_array().unwrap().len(), 1);
    assert_eq!(approved["execution"]["approval_audit"][0]["remember"], json!(true));
    let calls = agent.calls();
    assert!(calls.iter().any(|(cap, args)| cap == "approve"
        && args["remember"] == json!(true)
        && args["decision"] == json!("approve")));

    // 工作区修订变化后旧 remember 失效（下一次检查会清掉）。
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "dev", "content": "next revision"}),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_approval_check",
        json!({"project_id": "p1", "session_id": session_id, "apply": false}),
    );
    assert_eq!(checked["execution"]["remembered"], json!([]));
}

#[test]
fn flow_run_stop_cancels_execution_watch_agent_and_pending_decision() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "requirement_id": "req-stop",
            "effort": "demo-app",
            "idempotency_key": "run-stop-requirement"
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 60_000,
            "max_rounds": 50,
            "run_id": "run-stop",
            "signal": "requirement.done",
            "signal_key": "run-stop-requirement-done"
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let decision = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "流程门",
            "options": [{"id": "ok", "label": "确认"}],
            "source": "flow.on_pause",
            "run_id": "run-stop",
            "wait_id": "gate1#1"
        }),
    );
    let decision_id = decision["decision"]["id"].as_str().expect("decision id");
    let run = json!({
        "run_id": "run-stop",
        "flow": "webxui.workbench.pipeline",
        "status": "cancelled",
        "input": {
            "project_id": "p1",
            "requirement_id": "req-stop",
            "effort": "demo-app"
        }
    });
    let stopped = super::stop::apply_flow_stop(
        &wb,
        "run-stop",
        &run,
        &json!({"status": "cancelled", "reason": "用户取消"}),
    )
    .expect("stop");
    assert_eq!(stopped["stopped_executions"], json!(1), "{stopped}");
    assert_eq!(stopped["cancelled_decisions"], json!(1), "{stopped}");
    let record = super::agent::load_execution(&paths, execution_id).expect("record");
    assert_eq!(record["status"], json!("cancelled"));
    assert_eq!(record["stop_reason"], json!("用户取消"));
    assert_eq!(record["stop_source"], json!("flow"));
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("decision");
    assert_eq!(decision["status"], json!("cancelled"));
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "cancel" && arguments["session_id"] == json!(session_id)
    }));
    let mut task = Value::Null;
    for _ in 0..100 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("cancelled") || task["state"] == json!("completed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("cancelled"), "{task}");
}

#[test]
fn old_flow_stop_does_not_cancel_new_run_execution() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let old = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "run_id": "run-old",
            "requirement_id": "req-shared",
            "effort": "demo-app",
            "idempotency_key": "run-old-requirement"
        }),
    );
    let old_id = old["execution"]["id"].as_str().expect("old execution");
    let new = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "prototype",
            "run_id": "run-new",
            "requirement_id": "req-shared",
            "effort": "demo-app",
            "idempotency_key": "run-new-prototype"
        }),
    );
    let new_id = new["execution"]["id"].as_str().expect("new execution");
    let run = json!({
        "run_id": "run-old",
        "flow": "webxui.workbench.pipeline",
        "status": "cancelled",
        "input": {
            "project_id": "p1",
            "requirement_id": "req-shared",
            "effort": "demo-app"
        }
    });
    let stopped = super::stop::apply_flow_stop(
        &wb,
        "run-old",
        &run,
        &json!({"status": "cancelled", "reason": "旧 run 取消"}),
    )
    .expect("stop");
    assert_eq!(stopped["stopped_executions"], json!(1), "{stopped}");
    let old_record = super::agent::load_execution(&paths, old_id).expect("old record");
    let new_record = super::agent::load_execution(&paths, new_id).expect("new record");
    assert_eq!(old_record["status"], json!("cancelled"));
    assert_eq!(new_record["status"], json!("open"), "{new_record}");
}

#[test]
fn agent_execution_watch_stops_on_interrupted_without_waiting_for_signals() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "requirement_id": "req-watch-int",
            "effort": "demo-app",
            "idempotency_key": "run-watch-int-requirement"
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_interrupted(&session_id, true);
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 60_000,
            "max_rounds": 50,
            "run_id": "run-watch-int",
            "signal": "requirement.done",
            "signal_key": "run-watch-int-requirement-done"
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let mut record = Value::Null;
    for _ in 0..200 {
        record = super::agent::load_execution(&paths, execution_id).expect("record");
        if record["status"] == json!("interrupted") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(record["status"], json!("interrupted"), "{record}");
    let _ = task_id;
}

#[test]
fn agent_interrupted_event_marks_execution_and_cancels_pending_decision() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "requirement_id": "req-interrupted",
            "effort": "demo-app",
            "idempotency_key": "run-int-requirement"
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let decision = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "流程门",
            "options": [{"id": "ok", "label": "确认"}],
            "source": "flow.on_pause",
            "run_id": "run-int",
            "wait_id": "gate1#1"
        }),
    );
    let decision_id = decision["decision"]["id"].as_str().expect("decision id");
    let stopped = super::stop::handle_turn_interrupted(
        &wb,
        &json!({"session_id": session_id, "turn_id": "turn-1"}),
    )
    .expect("interrupted");
    assert_eq!(
        stopped["interrupted"].as_array().map(Vec::len),
        Some(1),
        "{stopped}"
    );
    let record = super::agent::load_execution(&paths, execution_id).expect("record");
    assert_eq!(record["status"], json!("interrupted"));
    assert_eq!(record["stop_source"], json!("agent"));
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("decision");
    assert_eq!(decision["status"], json!("cancelled"));
}

#[test]
fn recover_watches_marks_interrupted_session_without_signaling() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "requirement_id": "req-recover-int",
            "effort": "demo-app",
            "idempotency_key": "run-recover-int-requirement"
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_interrupted(&session_id, true);
    let recovered = super::recover_watches(&wb).expect("recover");
    assert!(
        recovered["recovered"].as_array().is_some_and(Vec::is_empty),
        "{recovered}"
    );
    let record = super::agent::load_execution(&paths, execution_id).expect("record");
    assert_eq!(record["status"], json!("interrupted"), "{record}");
}

#[test]
fn agent_interrupted_dev_ticket_keeps_interrupted_and_opens_failure_decision() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "开发中断恢复"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let implemented = call_ok(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    let effort = implemented["effort"].as_str().expect("effort").to_string();
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "development",
            "ticket_id": "1",
            "run_id": "run-dev-int",
            "requirement_id": req_id,
            "effort": "demo-app",
            "idempotency_key": "dev:1:req-dev-int"
        }),
    );
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let stopped = super::stop::handle_turn_interrupted(
        &wb,
        &json!({"session_id": session_id, "turn_id": "turn-1"}),
    )
    .expect("interrupted");
    assert_eq!(stopped["interrupted"].as_array().map(Vec::len), Some(1));
    let record = super::agent::load_execution(&paths, execution_id).expect("record");
    assert_eq!(record["status"], json!("interrupted"), "{record}");
    assert_eq!(record["stop_reason"], json!("agent 回合中断"));
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let failure = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.failure"))
        .expect("failure decision");
    assert_eq!(failure["status"], json!("pending"));
    assert_eq!(failure["links"]["ticket_id"], json!("1"));
    assert_eq!(failure["links"]["session_id"], json!(session_id));
    assert_eq!(failure["question"], json!("票据 1 失败：如何处理？"));
    assert_eq!(failure["question_reason"], json!("agent 回合中断"));

    host.runs.lock().unwrap().push(json!({
        "run_id": "run-dev-int",
        "status": "failed",
        "started_at": "2026-01-01T00:00:00Z",
    }));
    host.run_views.lock().unwrap().insert(
        "run-dev-int".to_string(),
        json!({
            "run_id": "run-dev-int",
            "status": "failed",
            "started_at": "2026-01-01T00:00:00Z",
            "finished_at": "2026-01-01T00:00:01Z",
            "error": {"class": "implementation_error", "detail": "开发阶段仍有未完成票据：1"},
            "input": {
                "project_id": "p1",
                "requirement_id": req_id,
                "effort": effort,
                "start_stage": "development"
            }
        }),
    );
    let requirements = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let row = &requirements["requirements"][0];
    assert_eq!(row["status"], json!("stopped_failed"));
    assert_eq!(
        row["flow_error"]["message"],
        json!("agent 回合中断：开发阶段仍有未完成票据：1")
    );
    assert_eq!(row["flow_error"]["stop_source"], json!("agent"));
    assert_eq!(
        row["pending_failure_decision"]["id"],
        json!(failure["id"])
    );
    assert_eq!(row["pending_failure_decision"]["ticket_id"], json!("1"));
    assert_eq!(
        row["pending_failure_decision"]["reason"],
        json!("agent 回合中断")
    );
    let error = call_err(
        &wb,
        &host,
        "wb_requirements_implement",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert!(error.contains("失败票据待处理"), "{error}");
    assert_eq!(host.starts.lock().unwrap().len(), 1, "不应启动第二条 run");
}

#[test]
fn flow_progress_message_emits_ui_event_without_project_lookup() {
    let message = super::host_events::flow_progress_message(&json!({
        "run_id": "run-progress",
        "flow": "webxui.workbench.pipeline",
        "status": "paused",
        "pause_reason": "gate",
        "pause_node": "gate1",
        "wait_id": "gate1#1",
    }))
    .expect("progress message");
    assert_eq!(message["type"], json!("workbench/event"));
    assert_eq!(message["event"], json!("flow.run.progress"));
    assert_eq!(message["payload"]["run_id"], json!("run-progress"));
    assert_eq!(message["payload"]["status"], json!("paused"));
    assert_eq!(message["payload"]["pause_reason"], json!("gate"));
    assert!(message.get("project_id").is_none());
    assert!(super::host_events::flow_progress_message(&json!({
        "run_id": "run-other",
        "flow": "other.flow",
        "status": "running",
    }))
    .is_none());
}

#[test]
fn flow_run_view_projects_steps_for_running_paused_failed_and_skipped_states() {
    let running = super::requirements::flow_run_view(
        &json!({
            "run_id": "run-dev",
            "status": "running",
            "input": {"start_stage": "development"},
            "nodes": {"dev_run": {"state": "started"}}
        }),
        "development",
    );
    assert_eq!(running["current_step"], json!("development"));
    for index in 0..4 {
        assert_eq!(running["steps"][index]["state"], json!("done"), "{running}");
    }
    assert_eq!(running["steps"][4]["state"], json!("active"));
    assert_eq!(running["steps"][5]["state"], json!("pending"));

    let paused = super::requirements::flow_run_view(
        &json!({
            "run_id": "run-gate",
            "status": "paused",
            "pause_reason": "gate",
            "pause_node": "gate1",
            "wait_id": "gate1#1",
            "input": {"start_stage": "requirement"},
            "nodes": {"req_open": {"state": "succeeded"}}
        }),
        "g1",
    );
    assert_eq!(paused["current_step"], json!("g1"));
    assert_eq!(paused["steps"][0]["state"], json!("done"));
    assert_eq!(paused["steps"][1]["state"], json!("waiting"));

    let failed = super::requirements::flow_run_view(
        &json!({
            "run_id": "run-fail",
            "status": "failed",
            "input": {"start_stage": "requirement"},
            "nodes": {
                "req_open": {"state": "succeeded"},
                "gate1": {"state": "succeeded"},
                "requirement_route": {"state": "succeeded"},
                "proto_open": {"state": "skipped"},
                "proto_chat": {"state": "skipped"},
                "spec_chat": {"state": "failed"}
            }
        }),
        "stopped_failed",
    );
    assert_eq!(failed["current_step"], json!("spec"));
    assert_eq!(failed["steps"][2]["state"], json!("skipped"));
    assert_eq!(failed["steps"][3]["state"], json!("failed"));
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
fn host_session_event_wakes_local_background_tasks() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, agent);
    let before = wb.wake_generation();
    super::host_events::handle_event(
        &wb,
        "agent.session.state_changed",
        json!({
            "session_id": "session-fake-1",
            "turn_id": "turn-1",
            "running": false,
            "state": "idle",
            "status": "completed",
        }),
    );
    assert!(
        wb.wake_generation() > before,
        "session state event must wake local watchers"
    );
    let before = wb.wake_generation();
    super::host_events::handle_event(
        &wb,
        "service.flow_run_changed",
        json!({"run_id": "run-x", "status": "cancelled"}),
    );
    assert!(
        wb.wake_generation() > before,
        "flow run event must wake local watchers even when run cannot be fetched"
    );
    let before = wb.wake_generation();
    super::host_events::handle_event(
        &wb,
        "service.flow_run_progress",
        json!({
            "run_id": "run-x",
            "flow": "webxui.workbench.pipeline",
            "status": "running",
        }),
    );
    assert_eq!(
        wb.wake_generation(),
        before,
        "progress event refreshes UI only; it must not wake background watchers"
    );
}

#[test]
fn agent_execution_watch_wakes_on_event_before_fallback_interval() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-watch-wake");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let status_calls = || {
        agent
            .calls()
            .into_iter()
            .filter(|(capability, _)| capability == "session_status")
            .count()
    };
    let before = status_calls();
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 60_000,
            "max_rounds": 50,
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    // 等初始立即检查完成，此时会话仍 running，watch 进入事件/兜底等待。
    let mut started = false;
    for _ in 0..200 {
        if status_calls() > before {
            started = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(started, "watch did not perform initial check");
    agent.set_running(&session_id, false);
    wb.notify_wake();
    let mut task = Value::Null;
    for _ in 0..200 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("completed") || task["state"] == json!("failed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if task["state"] != json!("completed") {
        let _ = call_ok(
            &wb,
            &host,
            "wb_tasks_cancel",
            json!({"id": task_id}),
        );
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["stopped"], json!("idle"), "{task}");
}

#[test]
fn agent_execution_watch_cancels_while_waiting_for_fallback() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-watch-cancel");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let status_calls = || {
        agent
            .calls()
            .into_iter()
            .filter(|(capability, _)| capability == "session_status")
            .count()
    };
    let before = status_calls();
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 60_000,
            "max_rounds": 50,
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    for _ in 0..200 {
        if status_calls() > before {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let cancelled = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
    assert_eq!(cancelled["cancelled"], json!(true));
    let mut task = Value::Null;
    for _ in 0..100 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("cancelled") || task["state"] == json!("completed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("cancelled"), "{task}");
}

#[test]
fn agent_execution_watch_runs_in_background_and_auto_approves() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-4");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_pending(&session_id, "call-bg", "read_file", json!({"path": "README.md"}));
    // 审批改为 agent 事件触发，不再由 watch 轮询发现。
    super::agent::approval_event(
        &wb,
        &json!({"session_id": session_id, "event": "requested"}),
    )
    .expect("approval event");
    let tasks = wb.tasks_list().expect("tasks");
    assert!(
        tasks["tasks"].as_array().into_iter().flatten().any(|task| {
            task["kind"] == json!("workbench.approval-watch")
                && task["idempotency_key"] == json!(format!("watch:{execution_id}"))
        }),
        "approval requested event must ensure an idempotent watcher: {tasks}"
    );
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 5,
            "max_rounds": 100
        }),
    );
    assert_eq!(watch["accepted"], json!(true));
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let mut task = Value::Null;
    for _ in 0..200 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("completed") || task["state"] == json!("failed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["stopped"], json!("idle"), "{task}");
    let after = call_ok(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "execution_id": execution_id}),
    );
    let audit = after["execution"]["approval_audit"]
        .as_array()
        .expect("audit");
    assert!(audit
        .iter()
        .any(|entry| entry["tool_call_id"] == json!("call-bg")
            && entry["decision"] == json!("approved")));
    assert!(agent
        .calls()
        .iter()
        .any(|(capability, arguments)| capability == "approve"
            && arguments["tool_call_id"] == json!("call-bg")));
}

#[test]
fn agent_execution_watch_applies_resolved_approval_decision() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "dev-watch-decision");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_pending(&session_id, "call-dec-watch", "exec", json!({"argv": ["cmd.exe", "/c", "dir"]}));
    let checked = super::agent::approval_event(
        &wb,
        &json!({"session_id": session_id, "event": "requested"}),
    )
    .expect("approval event");
    let decision_id = checked["results"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|row| row["decision_id"].as_str())
        .expect("approval decision was not opened")
        .to_string();
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 10,
            "max_rounds": 300
        }),
    );
    assert_eq!(watch["accepted"], json!(true));
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "approve", "source": "human"}),
    );
    let mut applied = false;
    for _ in 0..300 {
        let after = call_ok(
            &wb,
            &host,
            "wb_agent_execution_get",
            json!({"project_id": "p1", "execution_id": execution_id}),
        );
        let audit = after["execution"]["approval_audit"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if audit.iter().any(|entry| {
            entry["tool_call_id"] == json!("call-dec-watch")
                && entry["decision"] == json!("approve")
                && entry["source"] == json!("decision")
                && entry["decision_id"] == json!(decision_id)
        }) {
            applied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(applied, "watch did not apply the resolved Decision back to the agent");
    let mut task = Value::Null;
    for _ in 0..200 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("completed") || task["state"] == json!("failed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert!(agent
        .calls()
        .iter()
        .any(|(capability, arguments)| capability == "approve"
            && arguments["tool_call_id"] == json!("call-dec-watch")));
}

#[test]
fn flow_on_pause_decision_resolve_submits_gate_answer_to_flow() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");

    // 肯定答案（G1 approve）：提交 {ok:true, answer, feedback}，不取消/重启。
    let opened = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认需求拆解与票据",
            "options": [
                {"id": "approve", "label": "确认，进入原型"},
                {"id": "rework", "label": "退回修改需求"}
            ],
            "allow_free_text": true,
            "source": "flow.on_pause",
            "run_id": "run-approve",
            "wait_id": "gate1#1",
            "stage": "requirement",
            "gate": "G1"
        }),
    );
    let decision_id = opened["decision"]["id"].as_str().expect("decision id");
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "approve", "source": "human"}),
    );
    assert_eq!(resolved["decision"]["status"], json!("resolved"));
    assert_eq!(resolved["flow_submit"]["attempted"], json!(true));
    assert_eq!(resolved["flow_submit"]["ok"], json!(true));
    assert_eq!(resolved["flow_submit"]["action"], json!("submit"));
    let last = host.submits.lock().unwrap().last().cloned().expect("flow submit");
    assert_eq!(last["id"], json!("run-approve"));
    assert_eq!(last["wait_id"], json!("gate1#1"));
    assert_eq!(last["values"]["ok"], json!(true));
    assert_eq!(last["values"]["answer"], json!("approve"));
    assert!(host.cancels.lock().unwrap().is_empty());
    assert!(host.starts.lock().unwrap().is_empty());

    // 否定答案（G1 rework）：不 submit ok:false；取消旧 run 并从 requirement 重启。
    let opened = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认需求拆解与票据",
            "options": [
                {"id": "approve", "label": "确认，进入原型"},
                {"id": "rework", "label": "退回修改需求"}
            ],
            "allow_free_text": true,
            "source": "flow.on_pause",
            "run_id": "run-rework",
            "wait_id": "gate1#1",
            "stage": "requirement",
            "gate": "G1"
        }),
    );
    let decision_id = opened["decision"]["id"].as_str().expect("decision id");
    let submit_count = host.submits.lock().unwrap().len();
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "rework", "source": "human"}),
    );
    assert_eq!(resolved["decision"]["status"], json!("resolved"));
    assert_eq!(resolved["flow_submit"]["action"], json!("restart"));
    assert_eq!(resolved["flow_submit"]["start_stage"], json!("requirement"));
    assert_eq!(resolved["flow_submit"]["ok"], json!(true));
    assert_eq!(host.submits.lock().unwrap().len(), submit_count);
    let cancel = host.cancels.lock().unwrap().last().cloned().expect("cancel");
    assert_eq!(cancel["id"], json!("run-rework"));
    let started = host.starts.lock().unwrap().last().cloned().expect("restart");
    assert_eq!(started["flow"], json!("webxui.workbench.pipeline"));
    assert_eq!(started["input"]["project_id"], json!("p1"));
    assert_eq!(started["input"]["start_stage"], json!("requirement"));

    // G4 暂不发布：只取消旧 run，不重启。
    let opened = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认发布（G4）",
            "options": [
                {"id": "publish", "label": "确认发布"},
                {"id": "cancel", "label": "暂不发布"}
            ],
            "allow_free_text": false,
            "source": "flow.on_pause",
            "run_id": "run-cancel",
            "wait_id": "gate4#1",
            "stage": "release",
            "gate": "G4"
        }),
    );
    let decision_id = opened["decision"]["id"].as_str().expect("decision id");
    let start_count = host.starts.lock().unwrap().len();
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "cancel", "source": "human"}),
    );
    assert_eq!(resolved["flow_submit"]["action"], json!("cancel"));
    assert_eq!(host.starts.lock().unwrap().len(), start_count);
    assert_eq!(
        host.cancels.lock().unwrap().last().unwrap()["id"],
        json!("run-cancel")
    );

    // 普通 Decision（无 run_id/wait_id）不提交 flow。
    let plain = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({"project_id": "p1", "question": "普通问题", "options": [{"id": "approve", "label": "好"}]}),
    );
    let plain_id = plain["decision"]["id"].as_str().expect("plain id");
    let before = host.submits.lock().unwrap().len();
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": plain_id, "answer": "approve", "source": "human"}),
    );
    assert!(resolved.get("flow_submit").is_none(), "{resolved}");
    assert_eq!(host.submits.lock().unwrap().len(), before);
}

#[test]
fn editor_binding_draft_submit_is_cas_and_emits_flow_signal() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let bound = call_ok(
        &wb,
        &host,
        "wb_bind_workspace",
        json!({"project_id": "p1"}),
    );
    let binding = bound["binding_id"].as_str().expect("binding id").to_string();
    assert!(binding.starts_with("bind-"));
    let roots = bound["roots"].as_object().expect("roots");
    for key in ["project", "pages", "assets", "versions", "tables", "exports", "refine", "flows", "artifacts", "decisions"] {
        assert!(roots.contains_key(key), "missing root {key}");
    }
    assert!(workspace.join("webxui").join("assets").is_dir());
    assert!(workspace.join("webxui").join("exports").is_dir());

    let opened = call_ok(
        &wb,
        &host,
        "wb_editor_draft_open",
        json!({"project_id": "p1"}),
    );
    assert_eq!(opened["resumed"], json!(false));
    let base = opened["base_revision"].as_str().expect("base").to_string();
    let before = call_ok(&wb, &host, "wb_revision_get", json!({"project_id": "p1"}));
    let draft_content = json!({
        "format": "webxui-file/1",
        "id": "p1",
        "name": "Demo App",
        "pages": [
            {"name": "home", "title": "首页", "snapshot": {"surfaceId": "home", "components": []}},
            {"name": "home"},
            {"title": "缺名字"}
        ]
    });
    let saved = call_ok(
        &wb,
        &host,
        "wb_editor_draft_save",
        json!({"project_id": "p1", "content": draft_content}),
    );
    assert_eq!(saved["saved"], json!(true));
    assert_eq!(saved["stale"], json!(false));
    let after_draft = call_ok(&wb, &host, "wb_revision_get", json!({"project_id": "p1"}));
    assert_eq!(
        after_draft["revision"], before["revision"],
        "草稿保存不产生工作区修订"
    );

    // 外部写导致 base 过期 → 提交 stale，不覆盖。
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "外部修改"}),
    );
    let err = call_err(
        &wb,
        &host,
        "wb_editor_submit",
        json!({"project_id": "p1", "base_revision": base, "notify": {"run_id": "run-1"}}),
    );
    assert!(err.contains("stale_revision"), "{err}");
    assert!(host.signals.lock().unwrap().is_empty(), "stale 不投信号");
    let current = call_ok(&wb, &host, "wb_revision_get", json!({"project_id": "p1"}));
    let current_base = current["revision"].as_str().expect("current base").to_string();
    let submitted = call_ok(
        &wb,
        &host,
        "wb_editor_submit",
        json!({
            "project_id": "p1",
            "base_revision": current_base,
            "notify": {"run_id": "run-1", "signal": "prototype.submitted", "key": "submit-1"}
        }),
    );
    assert_eq!(submitted["submitted"], json!(true));
    assert_eq!(submitted["validation"]["ok"], json!(true));
    assert!(submitted["fix_count"].as_u64().unwrap_or(0) >= 3, "{submitted}");
    let file: Value = serde_json::from_slice(
        &fs::read(workspace.join("webxui").join("current.json")).expect("current.json"),
    )
    .expect("json");
    let pages = file["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 3);
    let names: Vec<&str> = pages.iter().filter_map(|page| page["name"].as_str()).collect();
    assert_eq!(names, ["home", "home-2", "page-3"]);
    assert!(pages[1]["title"].is_string());
    assert!(pages[1]["snapshot"]["components"].is_array());
    assert_eq!(file["format"], json!("webxui-file/1"));
    let submitted_rev = submitted["revision"]["revision"].as_str().expect("rev").to_string();
    assert_ne!(submitted_rev, current_base);
    let signals = host.signals.lock().unwrap().clone();
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0]["id"], json!("run-1"));
    assert_eq!(signals[0]["signal"], json!("prototype.submitted"));
    assert_eq!(signals[0]["key"], json!("submit-1"));
    assert_eq!(signals[0]["payload"]["revision"], json!(submitted_rev));
    assert!(!workspace.join(".workbench").join("editor-draft.json").exists());

    // 再次打开是新草稿；discard 删掉草稿。
    let reopened = call_ok(&wb, &host, "wb_editor_draft_open", json!({"project_id": "p1"}));
    assert_eq!(reopened["resumed"], json!(false));
    let discarded = call_ok(&wb, &host, "wb_editor_draft_discard", json!({"project_id": "p1"}));
    assert_eq!(discarded["discarded"], json!(true));

    // 无草稿且直接提交 content 时必须带 base_revision，不能绕过 CAS。
    let err = call_err(
        &wb,
        &host,
        "wb_editor_submit",
        json!({"project_id": "p1", "content": draft_content}),
    );
    assert!(err.contains("base_revision"), "{err}");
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
fn packaged_pipeline_flow_fixture_declares_stages_gates_and_registers() {
    let value: Value = serde_json::from_str(include_str!(
        "../../package/workbench-flows/workbench.pipeline.json"
    ))
    .expect("pipeline fixture json");
    assert_eq!(value["ir"], json!("flow/2.0"));
    assert_eq!(value["id"], json!("webxui.workbench.pipeline"));
    let bindings = value["bindings"].as_object().expect("bindings");
    for key in [
        "webxui.wb_agent_execution_open@0",
        "agent.chat@0",
        "webxui.wb_decisions_open@0",
        "webxui.wb_prompt_render@0",
        "webxui.wb_requirement_mode@0",
        "webxui.wb_dev_run@0",
    ] {
        assert!(bindings.contains_key(key), "missing fixed binding {key}");
    }
    for key in [
        "webxui.wb_completion_check@0",
        "webxui.wb_requirement_skip_complete@0",
        "webxui.wb_requirement_reopen_dev@0",
    ] {
        assert!(bindings.contains_key(key), "missing completion binding {key}");
    }
    let nodes = value["graph"]["nodes"].as_array().expect("nodes");
    for id in ["complete_open", "complete_skip", "complete_check", "complete_reopen_dev"] {
        assert!(
            nodes.iter().any(|node| node["id"] == json!(id)),
            "missing completion node {id}"
        );
    }
    for id in ["req_open", "proto_open", "spec_open"] {
        let node = nodes
            .iter()
            .find(|node| node["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing open node {id}"));
        assert_eq!(
            node["in"]["run_id"]["$from"],
            json!("/run_id"),
            "{id} must pass run_id so stop coordination is scoped to the run"
        );
    }
    let manifest: Value = serde_json::from_str(include_str!("../../package/manifest.json"))
        .expect("manifest json");
    let open_schema = manifest["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|capability| capability["name"] == json!("wb_agent_execution_open"))
        .expect("wb_agent_execution_open schema");
    assert!(
        open_schema["inputSchema"]["properties"]["run_id"].is_object(),
        "manifest must accept run_id for wb_agent_execution_open"
    );
    for gate in ["gate1", "gate4"] {
        let node = nodes
            .iter()
            .find(|node| node["id"] == json!(gate))
            .unwrap_or_else(|| panic!("missing gate {gate}"));
        assert_eq!(node["kind"], json!("human"));
        assert_eq!(
            node["on_pause"]["uses"],
            json!("webxui.wb_decisions_open@0"),
            "{gate} on_pause"
        );
    }
    let gate3 = nodes
        .iter()
        .find(|node| node["id"] == json!("gate3_rule"))
        .expect("gate3 rule");
    assert_eq!(gate3["out"]["source"], json!("rule"));
    let req_check = nodes
        .iter()
        .find(|node| node["id"] == json!("req_check"))
        .expect("req_check node");
    assert_eq!(
        req_check["in"]["requirement_id"]["$from"],
        json!("/input/requirement_id"),
        "req_check must pass requirement scope so stage_check does not fall back to legacy artifact"
    );
    assert_eq!(req_check["in"]["effort"]["$from"], json!("/input/effort"));
    for (id, signal) in [
        ("req_watch", "requirement.done"),
        ("proto_watch", "prototype.generated"),
        ("spec_watch", "spec.reviewed"),
    ] {
        let node = nodes
            .iter()
            .find(|node| node["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing watch node {id}"));
        assert_eq!(node["in"]["run_id"]["$from"], json!("/run_id"), "{id}");
        assert_eq!(node["in"]["signal"], json!(signal), "{id}");
        assert!(node["in"]["signal_key"]["$concat"].is_array(), "{id}");
        assert_eq!(
            node["in"]["interval_ms"],
            json!(15000),
            "{id} uses a low-frequency fallback; events wake it"
        );
    }
    let dev_run = nodes
        .iter()
        .find(|node| node["id"] == json!("dev_run"))
        .expect("dev_run node");
    assert_eq!(
        dev_run["in"]["interval_ms"],
        json!(15000),
        "dev_run uses a low-frequency fallback; events wake it"
    );
    for id in ["req_chat_init", "req_chat_add", "proto_chat", "spec_chat"] {
        let node = nodes
            .iter()
            .find(|node| node["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing chat node {id}"));
        assert!(
            node["in"].get("callbacks").is_none(),
            "{id} must not signal flow completion on turn end; pending questions would advance early"
        );
    }
    for id in ["proto_open", "dev_run", "req_watch", "spec_open"] {
        let node = nodes
            .iter()
            .find(|node| node["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing node {id}"));
        assert_eq!(node["join"], json!("any"), "{id} joins conditional branches");
    }
    for id in ["req_chat_init", "req_chat_add"] {
        let node = nodes
            .iter()
            .find(|node| node["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing node {id}"));
        assert_eq!(
            node["in"]["attachments"]["$from"],
            json!("/nodes/req_mode/out/attachments"),
            "{id} passes requirement attachments"
        );
    }
    let proto_chat = nodes
        .iter()
        .find(|node| node["id"] == json!("proto_chat"))
        .expect("proto_chat node");
    assert_eq!(
        proto_chat["in"]["attachments"]["$from"],
        json!("/nodes/proto_attachments/out/attachments"),
        "proto_chat passes requirement attachments"
    );
    let proto_attachments = nodes
        .iter()
        .find(|node| node["id"] == json!("proto_attachments"))
        .expect("proto_attachments node");
    assert_eq!(
        proto_attachments["uses"],
        json!("webxui.wb_requirement_mode@0")
    );
    let signals: Vec<String> = nodes
        .iter()
        .filter(|node| node["kind"] == json!("wait"))
        .filter_map(|node| node["for"]["signal"].as_str().map(str::to_string))
        .collect();
    assert!(signals.contains(&"requirement.done".to_string()));
    assert!(signals.contains(&"prototype.generated".to_string()));
    assert!(signals.contains(&"prototype.confirmed".to_string()));
    assert!(signals.contains(&"development.done".to_string()));
    for node in nodes.iter().filter(|node| node["kind"] == json!("task")) {
        assert!(
            node["uses"].as_str().is_some_and(|uses| uses.contains('@')),
            "task uses missing major: {node}"
        );
        if node["uses"] == json!("agent.chat@0") {
            assert_eq!(node["in"]["max_model_steps"], json!(64), "chat step guard {node}");
        }
    }
    let edges = value["graph"]["edges"].as_array().expect("edges");
    assert!(edges.iter().any(|edge| edge["from"] == json!("start") && edge["to"] == json!("req_mode") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("req_mode") && edge["to"] == json!("req_open")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("req_open") && edge["to"] == json!("req_prompt_init") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("req_open") && edge["to"] == json!("req_prompt_add") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("start") && edge["to"] == json!("proto_open") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("proto_open") && edge["to"] == json!("proto_attachments")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("proto_attachments") && edge["to"] == json!("proto_prompt")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("gate1") && edge["to"] == json!("requirement_route") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("requirement_route") && edge["to"] == json!("proto_open") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("requirement_route") && edge["to"] == json!("spec_open") && edge.get("when").is_some()));
    assert!(!edges.iter().any(|edge| edge["from"] == json!("gate1") && edge["to"] == json!("proto_open")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("start") && edge["to"] == json!("dev_run") && edge.get("when").is_some()));
    assert!(!nodes.iter().any(|node| node["id"] == json!("gate2")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("proto_check") && edge["to"] == json!("spec_open") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("proto_check") && edge["to"] == json!("proto_edit_wait") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("proto_edit_wait") && edge["to"] == json!("spec_open")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("spec_check") && edge["to"] == json!("dev_run")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("spec_watch") && edge["to"] == json!("spec_done_wait")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("dev_run") && edge["to"] == json!("dev_wait")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("dev_check") && edge["to"] == json!("complete_skip") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("dev_check") && edge["to"] == json!("complete_open") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("complete_skip") && edge["to"] == json!("gate3_rule")));
    assert!(edges.iter().any(|edge| edge["from"] == json!("complete_check") && edge["to"] == json!("gate3_rule") && edge.get("when").is_some()));
    assert!(edges.iter().any(|edge| edge["from"] == json!("complete_check") && edge["to"] == json!("complete_reopen_dev") && edge.get("when").is_some()));
    assert!(!edges.iter().any(|edge| edge["from"] == json!("dev_chat") || edge["to"] == json!("dev_chat")));
    // 宿主校验禁止图内环：不得再出现 complete_check -> dev_run 这类回边。
    let mut graph: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for edge in edges {
        graph
            .entry(edge["from"].as_str().unwrap_or("").to_string())
            .or_default()
            .push(edge["to"].as_str().unwrap_or("").to_string());
    }
    fn has_cycle(
        node: &str,
        graph: &std::collections::BTreeMap<String, Vec<String>>,
        visiting: &mut std::collections::BTreeSet<String>,
        done: &mut std::collections::BTreeSet<String>,
    ) -> bool {
        if done.contains(node) {
            return false;
        }
        if !visiting.insert(node.to_string()) {
            return true;
        }
        for next in graph.get(node).into_iter().flatten() {
            if has_cycle(next, graph, visiting, done) {
                return true;
            }
        }
        visiting.remove(node);
        done.insert(node.to_string());
        false
    }
    let mut visiting = std::collections::BTreeSet::new();
    let mut done = std::collections::BTreeSet::new();
    for node in nodes {
        if has_cycle(
            node["id"].as_str().unwrap_or(""),
            &graph,
            &mut visiting,
            &mut done,
        ) {
            panic!("pipeline flow must be acyclic for host validation");
        }
    }

    let host = FakeHost::default();
    let registered = flows::register(
        &host,
        &json!({"definitions": [{"id": value["id"], "definition": value}]}),
    )
    .expect("register pipeline");
    assert_eq!(registered["flows"][0]["action"], json!("upserted"));
    let dir = temp_root("pipeline-flows");
    fs::write(
        dir.join("workbench.pipeline.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .expect("fixture file");
    let synced = flows::sync_directory(&host, &dir).expect("sync packaged flows");
    assert_eq!(synced["flows"][0]["action"], json!("unchanged"));
}

#[test]
fn dev_stage_selects_ready_ticket_requires_tdd_verification_and_handles_failure() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A 基础能力", "todo", &[], None),
            (2, "B 下游", "todo", &[1], None),
        ],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let next = call_ok(&wb, &host, "wb_dev_next_ticket", json!({"project_id": "p1"}));
    assert_eq!(next["ticket"]["id"], json!("1"));
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    assert_eq!(started["ticket"]["id"], json!("1"));
    assert_eq!(started["ticket"]["status"], json!("doing"));
    assert_eq!(tracker.ticket_status("demo-app", 1), "claimed");
    let session_id = started["execution"]["session_id"].as_str().expect("session");
    assert!(session_id.starts_with("session-fake-"));
    let prompt = started["prompt"].as_str().expect("prompt");
    assert!(prompt.starts_with("/implement "), "{prompt}");
    assert!(prompt.contains("tdd"), "{prompt}");
    assert!(prompt.contains("code-review"), "{prompt}");
    assert!(prompt.contains("matt"), "{prompt}");
    assert!(prompt.contains(workspace.to_string_lossy().as_ref()), "{prompt}");
    assert_eq!(started["agent_call_hint"]["arguments"]["session_id"], json!(session_id));
    let execution_id = started["execution"]["id"].as_str().expect("exec id").to_string();

    let err = call_err(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "verification": {"build_ok": true, "tests_ok": false}
        }),
    );
    assert!(err.contains("验证未通过"), "{err}");

    // 工作区有未提交改动 → 不能结票。
    fs::write(workspace.join("uncommitted.txt"), "dirty").expect("dirty file");
    let err = call_err(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "verification": {"build_ok": true, "tests_ok": true}
        }),
    );
    assert!(err.contains("未提交改动"), "{err}");
    fs::remove_file(workspace.join("uncommitted.txt")).expect("clean");

    let completed = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(completed["execution"]["status"], json!("completed"));
    assert_eq!(completed["progress"]["tickets"]["done"], json!(1));
    assert_eq!(tracker.ticket_status("demo-app", 1), "resolved");
    let next = call_ok(&wb, &host, "wb_dev_next_ticket", json!({"project_id": "p1"}));
    assert_eq!(next["ticket"]["id"], json!("2"));
    let started_b = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "2"}),
    );
    assert_eq!(started_b["ticket"]["id"], json!("2"));
    let execution_b = started_b["execution"]["id"].as_str().expect("exec b").to_string();
    let failed = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_fail",
        json!({
            "project_id": "p1",
            "ticket_id": "2",
            "execution_id": execution_b,
            "reason": "构建失败"
        }),
    );
    assert_eq!(failed["status"], json!("blocked"));
    assert_eq!(failed["decision"]["source"], json!("agent.failure"));
    assert_eq!(failed["decision"]["links"]["ticket_id"], json!("2"));
    assert_eq!(tracker.ticket_status("demo-app", 2), "blocked");
    let options: Vec<&str> = failed["decision"]["options"]
        .as_array()
        .expect("options")
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(options, ["retry", "ai", "back", "cancel"]);
    assert!(agent.calls().iter().any(|(cap, args)| cap == "session_new"
        && args["active"] == json!(false)));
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
fn stage_check_requires_artifacts_tickets_prototype_and_done_tickets() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        None,
        &[],
    ));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    assert!(!_workspace.join("webxui").join("pages").join("home.svelte").exists());
    let err = call_err(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "requirement"}),
    );
    assert!(err.contains("requirement"), "{err}");
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "需求"}),
    );
    tracker.set_snapshot(deck_snapshot("demo-app", Some("规格"), &[]));
    let ok = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "requirement"}),
    );
    assert_eq!(ok["ok"], json!(true));
    assert_eq!(ok["tracker"], json!("deck"));
    let err = call_err(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "spec"}),
    );
    assert!(err.contains("实施票"), "{err}");
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("规格"),
        &[
            (1, "基础", "todo", &[], None),
            (2, "界面", "todo", &[], None),
        ],
    ));
    let ok = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "spec"}),
    );
    assert_eq!(ok["ok"], json!(true));
    assert_eq!(ok["tickets"]["total"], json!(2));
    assert_eq!(ok["tracker"], json!("deck"));
    let err = call_err(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "prototype"}),
    );
    assert!(err.contains("Svelte 页面"), "{err}");
    fs::write(
        _workspace.join("webxui").join("pages").join("home.svelte"),
        "<main data-wx-id=\"home-main\">首页</main>\n",
    )
    .unwrap();
    let ok = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "prototype"}),
    );
    assert_eq!(ok["pages"], json!(1));
    assert_eq!(ok["pageSourceHash"].as_str().map(str::len), Some(64));
    let err = call_err(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "development"}),
    );
    assert!(err.contains('1'), "{err}");
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("规格"),
        &[
            (1, "基础", "resolved", &[], None),
            (2, "界面", "resolved", &[], None),
        ],
    ));
    let ok = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({"project_id": "p1", "stage": "development"}),
    );
    assert_eq!(ok["tickets"]["done"], json!(2));
}

#[test]
fn decisions_list_paginates_and_history_orders_desc() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let mut ids = Vec::new();
    for index in 0..3 {
        let opened = call_ok(
            &wb,
            &host,
            "wb_decisions_open",
            json!({
                "project_id": "p1",
                "question": format!("问题 {index}"),
                "options": [
                    {"id": "local", "label": "本地"},
                    {"id": "remote", "label": "远端"}
                ],
                "allow_free_text": false,
                "resolver": {"kind": "human", "auto": false},
                "source": "agent.question"
            }),
        );
        ids.push(opened["decision"]["id"].as_str().expect("id").to_string());
    }
    for index in [0, 2] {
        call_ok(
            &wb,
            &host,
            "wb_decisions_resolve",
            json!({"project_id": "p1", "id": ids[index], "answer": "local", "source": "human"}),
        );
    }
    let first = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1", "history": true, "order": "desc", "limit": 1, "offset": 0}),
    );
    assert_eq!(first["total"], json!(2), "{first}");
    assert_eq!(first["pending"], json!(1), "{first}");
    assert_eq!(first["history"], json!(2), "{first}");
    assert_eq!(first["decisions"].as_array().unwrap().len(), 1, "{first}");
    assert_eq!(first["has_more"], json!(true), "{first}");
    let second = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1", "history": true, "order": "desc", "limit": 1, "offset": 1}),
    );
    assert_eq!(second["decisions"].as_array().unwrap().len(), 1, "{second}");
    assert_eq!(second["has_more"], json!(false), "{second}");
    assert_ne!(
        first["decisions"][0]["id"],
        second["decisions"][0]["id"],
        "pages must not overlap"
    );
    let pending = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1", "status": "pending", "order": "asc", "limit": 1}),
    );
    assert_eq!(pending["pending"], json!(1), "{pending}");
    assert_eq!(pending["decisions"].as_array().unwrap().len(), 1, "{pending}");
    assert_eq!(pending["has_more"], json!(false), "{pending}");
}

#[test]
fn decisions_auto_resolve_and_suggest() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");

    // rule + auto=true + default_option：open 时直接定案并写审计。
    let rule = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "规则自动",
            "options": [
                {"id": "approve", "label": "通过"},
                {"id": "rework", "label": "退回"}
            ],
            "resolver": {"kind": "rule", "auto": true, "default_option": "approve", "rationale": "规则通过"},
            "source": "rule"
        }),
    );
    assert_eq!(rule["decision"]["status"], json!("resolved"), "{rule}");
    assert_eq!(rule["auto_resolved"], json!(true));
    assert_eq!(rule["decision"]["resolution"]["source"], json!("rule"));
    assert_eq!(rule["decision"]["resolution"]["rationale"], json!("规则通过"));
    assert_eq!(rule["decision"]["answer"]["value"], json!("approve"));

    // ai + auto=false：保持 pending，wb_decisions_suggest 返回调用方提供的建议。
    let ai = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "AI 建议",
            "options": [
                {"id": "local", "label": "本地"},
                {"id": "remote", "label": "远端"}
            ],
            "resolver": {"kind": "ai", "auto": false},
            "ai_recommendation": {
                "answer": {"value": "remote", "label": "远端"},
                "rationale": "推荐远端",
                "confidence": 0.8
            },
            "source": "ai"
        }),
    );
    assert_eq!(ai["decision"]["status"], json!("pending"));
    let ai_id = ai["decision"]["id"].as_str().expect("ai id");
    let suggested = call_ok(
        &wb,
        &host,
        "wb_decisions_suggest",
        json!({"project_id": "p1", "id": ai_id}),
    );
    assert_eq!(suggested["suggestion"]["answer"]["value"], json!("remote"));
    assert_eq!(suggested["suggestion"]["source"], json!("ai"));
    assert_eq!(suggested["suggestion"]["rationale"], json!("推荐远端"));
    assert_eq!(suggested["suggestion"]["confidence"], json!(0.8));
    assert_eq!(suggested["decision"]["status"], json!("pending"));

    // ai + auto=true：直接采用 AI 建议定案并保留 rationale/confidence 审计。
    let auto = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "AI 自动",
            "options": [
                {"id": "local", "label": "本地"},
                {"id": "remote", "label": "远端"}
            ],
            "resolver": {"kind": "ai", "auto": true},
            "ai_recommendation": {
                "answer": {"value": "remote", "label": "远端"},
                "rationale": "推荐远端",
                "confidence": 0.8
            },
            "source": "ai"
        }),
    );
    assert_eq!(auto["decision"]["status"], json!("resolved"), "{auto}");
    assert_eq!(auto["decision"]["resolution"]["source"], json!("ai"));
    assert_eq!(auto["decision"]["resolution"]["rationale"], json!("推荐远端"));
    assert_eq!(auto["decision"]["resolution"]["confidence"], json!(0.8));
    assert_eq!(auto["decision"]["answer"]["value"], json!("remote"));
}

#[test]
fn artifacts_stale_propagation_graph_and_reconcile() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    for (kind, content) in [
        ("requirement", json!("需求 v1")),
        ("prototype", json!({"pages": [{"name": "home"}]})),
        ("dev", json!("开发 v1")),
    ] {
        call_ok(
            &wb,
            &host,
            "wb_artifact_put",
            json!({
                "project_id": "p1",
                "kind": kind,
                "content": content,
            }),
        );
    }

    // 已有一个同项目的 paused run（带完整 input 供对账过滤）。
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-old",
        "flow": "webxui.workbench.pipeline",
        "status": "paused"
    }));
    host.run_views.lock().unwrap().insert(
        "run-old".to_string(),
        json!({
            "run_id": "run-old",
            "input": {"project_id": "p1"}
        }),
    );

    // 上游 requirement 内容变化 → 已存在的下游全部 stale。
    let changed = call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "需求 v2"}),
    );
    let stale = changed["stale_artifacts"].as_array().expect("stale list");
    for kind in ["prototype", "dev"] {
        assert!(stale.iter().any(|row| row == kind), "{kind}: {changed}");
        let got = call_ok(
            &wb,
            &host,
            "wb_artifact_get",
            json!({"project_id": "p1", "kind": kind}),
        );
        assert_eq!(got["artifact"]["stale"], json!(true), "{got}");
        assert!(
            got["artifact"]["stale_by"]
                .as_array()
                .unwrap()
                .contains(&json!("requirement")),
            "{got}"
        );
    }

    let graph = call_ok(
        &wb,
        &host,
        "wb_artifacts_graph",
        json!({"project_id": "p1", "kind": "requirement"}),
    );
    let down = graph["impact"]["downstream"].as_array().expect("downstream");
    for kind in ["prototype", "dev"] {
        assert!(down.iter().any(|row| row == kind), "{kind}: {graph}");
        assert!(
            graph["impact"]["stale_downstream"]
                .as_array()
                .unwrap()
                .contains(&json!(kind)),
            "{kind}: {graph}"
        );
    }

    // 对账：取消同项目旧 run，并从最早受影响阶段（requirement）起新 run。
    let reconciled = call_ok(
        &wb,
        &host,
        "wb_artifacts_reconcile",
        json!({"project_id": "p1"}),
    );
    assert_eq!(reconciled["reconciled"], json!(true), "{reconciled}");
    assert_eq!(reconciled["start_stage"], json!("requirement"));
    assert_eq!(reconciled["cancelled"].as_array().unwrap().len(), 1);
    assert_eq!(reconciled["cancelled"][0]["id"], json!("run-old"));
    assert_eq!(reconciled["started"]["id"], json!("run-new"));
    assert_eq!(
        host.cancels.lock().unwrap().last().unwrap()["id"],
        json!("run-old")
    );
    let started = host.starts.lock().unwrap().last().cloned().expect("start");
    assert_eq!(started["input"]["project_id"], json!("p1"));
    assert_eq!(started["input"]["start_stage"], json!("requirement"));

    // 重写 prototype 清除自身 stale，但会把下游 dev 标 stale。
    let prototype = call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "prototype", "content": {"pages": [{"name": "home", "title": "v2"}]}}),
    );
    assert_eq!(prototype["artifact"]["stale"], json!(false));
    let dev = call_ok(
        &wb,
        &host,
        "wb_artifact_get",
        json!({"project_id": "p1", "kind": "dev"}),
    );
    assert_eq!(dev["artifact"]["stale"], json!(true));

    // restart=false：只取消不重启。
    let starts_before = host.starts.lock().unwrap().len();
    let reconciled = call_ok(
        &wb,
        &host,
        "wb_artifacts_reconcile",
        json!({"project_id": "p1", "restart": false}),
    );
    assert_eq!(reconciled["started"], json!(null));
    assert_eq!(host.starts.lock().unwrap().len(), starts_before);
}

#[test]
fn agent_execution_watch_creates_and_applies_interaction_decision() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "interaction-1");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [
                {"id": "local", "label": "本地"},
                {"id": "remote", "label": "远端"}
            ]
        }),
    );
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 10,
            "max_rounds": 400
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let mut decision_id = String::new();
    for _ in 0..300 {
        let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
        if let Some(row) = listed["decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["source"] == json!("agent.question"))
        {
            decision_id = row["id"].as_str().expect("decision id").to_string();
            assert_eq!(row["links"]["interaction_id"], json!("deploy"));
            assert_eq!(row["options"].as_array().unwrap().len(), 2);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!decision_id.is_empty(), "interaction decision was not opened");

    // 幂等：再次检查不重复建 Decision。
    call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    assert_eq!(
        listed["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["source"] == json!("agent.question"))
            .count(),
        1
    );

    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "remote", "source": "human"}),
    );
    let mut applied = false;
    for _ in 0..300 {
        if agent.calls().iter().any(|(capability, arguments)| {
            capability == "chat"
                && arguments["interaction_responses"][0]["interactionId"] == json!("deploy")
                && arguments["interaction_responses"][0]["selected"] == json!(["remote"])
        }) {
            applied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(applied, "watch did not write interaction_responses back to the agent");
    let matches_audit = |after: &Value| {
        after["execution"]["interaction_audit"]
            .as_array()
            .is_some_and(|audit| {
                audit.iter().any(|entry| {
                    entry["decision_id"] == json!(decision_id)
                        && entry["interaction_id"] == json!("deploy")
                        && entry["selected"] == json!(["remote"])
                        && entry["applied"] == json!(true)
                })
            })
    };
    let mut after = Value::Null;
    for _ in 0..300 {
        after = call_ok(
            &wb,
            &host,
            "wb_agent_execution_get",
            json!({"project_id": "p1", "execution_id": execution_id}),
        );
        if matches_audit(&after) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches_audit(&after), "decision_id={decision_id} after={after}");
    let again = call_ok(
        &wb,
        &host,
        "wb_agent_apply_decision",
        json!({"project_id": "p1", "decision_id": decision_id}),
    );
    assert_eq!(again["already_applied"], json!(true));
    let mut task = Value::Null;
    for _ in 0..200 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("completed") || task["state"] == json!("failed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["stopped"], json!("idle"), "{task}");
}

#[test]
fn requirement_mode_uses_wayfinder_first_then_ai_choice() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot("demo-app", None, &[]));
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let initial = call_ok(&wb, &host, "wb_requirement_mode", json!({"project_id": "p1"}));
    assert_eq!(initial["initial"], json!(true), "{initial}");
    assert_eq!(initial["mode"], json!("wayfinder"));
    assert_eq!(initial["effort"], json!("demo-app"));
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "requirement", "content": "todo app"}),
    );
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("spec"),
        &[(1, "基础", "todo", &[], None)],
    ));
    let later = call_ok(&wb, &host, "wb_requirement_mode", json!({"project_id": "p1"}));
    assert_eq!(later["initial"], json!(false), "{later}");
    assert_eq!(later["mode"], json!("ai_choice"), "{later}");
    assert_eq!(later["existing"]["spec"], json!(true));
    assert_eq!(later["existing"]["tickets"], json!(1));
}

#[test]
fn prompt_templates_render_and_reject_missing_variables() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let initial = call_ok(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "requirement-initial",
            "variables": {
                "project_id": "p1",
                "requirement_id": "req-0001",
                "requirement_body": "做一个待办应用",
                "effort": "demo-app-req-0001",
                "feedback": "上次门退回意见：补充验收"
            }
        }),
    );
    let prompt = initial["prompt"].as_str().expect("prompt");
    assert!(prompt.starts_with("/wayfinder "), "{prompt}");
    assert!(prompt.contains("p1"));
    assert!(prompt.contains("demo-app"));
    assert!(prompt.contains("deck_context"));
    assert!(prompt.contains("to-spec"));
    assert!(prompt.contains("to-tickets"));
    assert!(prompt.contains("不要"));
    assert!(prompt.contains("G2"));
    assert!(prompt.contains("补充验收"));
    assert!(!prompt.contains("{{"));
    assert!(!prompt.contains("不要使用 deck"));
    let added = call_ok(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "requirement-added",
            "variables": {
                "project_id": "p1",
                "requirement_id": "req-0001",
                "requirement_body": "新增筛选需求",
                "effort": "demo-app-req-0001",
                "feedback": ""
            }
        }),
    );
    let added_prompt = added["prompt"].as_str().expect("added prompt");
    assert!(added_prompt.contains("wayfinder"));
    assert!(added_prompt.contains("grill-with-docs"));
    assert!(added_prompt.contains("deck_context"));
    assert!(added_prompt.contains("to-tickets"));
    assert!(added_prompt.contains("不要"));
    assert!(added_prompt.contains("G2"));
    let prototype = call_ok(
        &wb,
        &host,
        "wb_prompt_render",
        json!({"name": "prototype", "variables": {"project_id": "p1", "requirement_id": "req-0001", "effort": "demo-app-req-0001", "feedback": ""}}),
    );
    let prototype_prompt = prototype["prompt"].as_str().expect("proto");
    assert!(prototype_prompt.contains("svelte_file_write"), "{prototype_prompt}");
    assert!(!prototype_prompt.contains("kind=prototype"));
    let dev = call_ok(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "dev-ticket",
            "variables": {
                "project_id": "p1",
                "requirement_id": "req-0001",
                "effort": "demo-app-req-0001",
                "workspace": "D:/demo/.worktrees/1",
                "ticket_id": "1",
                "ticket_title": "基础能力",
                "ticket_description": "实现基础能力",
                "execution_id": "exec-1",
                "code_review_instruction": "完成后调用 Skill 工具加载 code-review，按 Standards + Spec 双轴审查本会话改动并修复。"
            }
        }),
    );
    let dev_prompt = dev["prompt"].as_str().expect("dev prompt");
    assert!(dev_prompt.contains("放在同一条回复的多个 tool_calls"), "{dev_prompt}");
    assert!(dev_prompt.contains("exec/本地脚本"), "{dev_prompt}");
    assert!(dev_prompt.contains("wb_dev_ticket_finish"), "{dev_prompt}");
    let error = call_err(
        &wb,
        &host,
        "wb_prompt_render",
        json!({"name": "requirement-initial", "variables": {"project_id": "p1", "effort": "demo-app"}}),
    );
    assert!(error.contains("未替换变量"), "{error}");
}

#[test]
fn headless_projects_render_headless_prompts_and_keep_pageful_prompts() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, pageful_workspace) = create_project(&wb, &host, "complex");
    let pageful = call_ok(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "requirement-initial",
            "variables": {
                "project_id": "p1",
                "requirement_id": "req-0001",
                "requirement_body": "新增后端能力",
                "effort": "demo-app",
                "feedback": ""
            }
        }),
    );
    let pageful_prompt = pageful["prompt"].as_str().expect("pageful prompt");
    assert!(pageful_prompt.contains("页面交付约束"), "{pageful_prompt}");
    assert!(pageful_prompt.contains("data-wx-id"), "{pageful_prompt}");

    let headless_workspace = temp_dir("prompt-headless-workspace");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-headless",
            "workspace": headless_workspace.to_string_lossy(),
            "title": "Headless Prompt",
            "kind": "complex",
            "headless": true
        }),
    );
    assert_eq!(created["project"]["headless"], json!(true));
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "requirement-initial",
            json!({"requirement_body": "新增后端能力"}),
            "requirement.done",
        ),
        (
            "requirement-added",
            json!({"requirement_body": "新增后端能力"}),
            "requirement.done",
        ),
        ("spec-review", json!({}), "spec.reviewed"),
        ("spec-complete", json!({}), "completion.checked"),
        (
            "dev-ticket",
            json!({
                "workspace": headless_workspace.to_string_lossy(),
                "ticket_id": "t1",
                "ticket_title": "后端能力",
                "ticket_description": "实现接口",
                "execution_id": "exec-1",
                "code_review_instruction": "完成后加载 code-review 技能。"
            }),
            "wb_dev_ticket_finish",
        ),
    ];
    for (name, extra, expected) in cases {
        let mut variables = json!({
            "project_id": "p-headless",
            "requirement_id": "req-0001",
            "effort": "headless-effort",
            "feedback": ""
        });
        for (key, value) in extra.as_object().expect("extra variables") {
            variables[key.as_str()] = value.clone();
        }
        let rendered = call_ok(
            &wb,
            &host,
            "wb_prompt_render",
            json!({"name": name, "variables": variables}),
        );
        let prompt = rendered["prompt"].as_str().expect("headless prompt");
        assert!(prompt.contains("无页面应用"), "{name}: {prompt}");
        assert!(!prompt.contains("data-wx-id"), "{name}: {prompt}");
        assert!(!prompt.contains("PageCodec"), "{name}: {prompt}");
        assert!(prompt.contains(expected), "{name}: {prompt}");
    }
    let prototype_error = call_err(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "prototype",
            "variables": {
                "project_id": "p-headless",
                "requirement_id": "req-0001",
                "effort": "headless-effort",
                "feedback": ""
            }
        }),
    );
    assert!(prototype_error.contains("无页面应用"), "{prototype_error}");

    let headless_project = store::project(&paths, "p-headless").expect("headless project");
    let ticket = json!({"id": "t1", "title": "后端能力", "description": "实现接口"});
    let dev_prompt = super::dev::dev_prompt(
        &wb,
        &headless_project,
        &ticket,
        "exec-1",
        "headless-effort",
        Some("req-0001"),
        &headless_workspace,
        false,
    )
    .expect("headless dev prompt");
    assert!(dev_prompt.contains("无页面应用"), "{dev_prompt}");
    assert!(!dev_prompt.contains("data-wx-id"), "{dev_prompt}");
    let serial_headless = super::dev::dev_prompt(
        &wb,
        &headless_project,
        &ticket,
        "exec-1",
        "headless-effort",
        Some("req-0001"),
        &headless_workspace,
        true,
    )
    .expect("serial headless dev prompt");
    assert!(serial_headless.contains("共享 git worktree 工作区"), "{serial_headless}");
    assert!(serial_headless.contains("同一会话会按顺序处理该需求的全部票据"), "{serial_headless}");
    assert!(serial_headless.contains("无页面应用"), "{serial_headless}");
    assert!(!serial_headless.contains("当前票据的独立 git worktree"), "{serial_headless}");
    assert!(!serial_headless.contains("{{"), "{serial_headless}");

    let pageful_project = store::project(&paths, "p1").expect("pageful project");
    let pageful_dev = super::dev::dev_prompt(
        &wb,
        &pageful_project,
        &ticket,
        "exec-1",
        "demo-app",
        Some("req-0001"),
        &pageful_workspace,
        false,
    )
    .expect("pageful dev prompt");
    assert!(pageful_dev.contains("data-wx-id"), "{pageful_dev}");
    let serial_pageful = super::dev::dev_prompt(
        &wb,
        &pageful_project,
        &ticket,
        "exec-1",
        "demo-app",
        Some("req-0001"),
        &pageful_workspace,
        true,
    )
    .expect("serial pageful dev prompt");
    assert!(serial_pageful.contains("共享 git worktree 工作区"), "{serial_pageful}");
    assert!(serial_pageful.contains("data-wx-id"), "{serial_pageful}");
    assert!(!serial_pageful.contains("当前票据的独立 git worktree"), "{serial_pageful}");
    assert!(!serial_pageful.contains("{{"), "{serial_pageful}");
    let _ = fs::remove_dir_all(&headless_workspace);
    let _ = fs::remove_dir_all(&pageful_workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn self_hosted_ui_projects_render_self_ui_prompts_and_reject_prototype() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("prompt-self-ui-workspace");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p-self-ui-prompt",
            "workspace": workspace.to_string_lossy(),
            "title": "Self UI Prompt",
            "kind": "complex",
            "self_hosted_ui": true
        }),
    );
    assert_eq!(created["project"]["self_hosted_ui"], json!(true));
    assert_eq!(created["project"]["headless"], json!(false));
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "requirement-initial",
            json!({"requirement_body": "接入自带 WebASM UI"}),
            "requirement.done",
        ),
        (
            "requirement-added",
            json!({"requirement_body": "接入自带 WebASM UI"}),
            "requirement.done",
        ),
        ("spec-review", json!({}), "spec.reviewed"),
        ("spec-complete", json!({}), "completion.checked"),
        (
            "dev-ticket",
            json!({
                "workspace": workspace.to_string_lossy(),
                "ticket_id": "t1",
                "ticket_title": "打包 WebASM",
                "ticket_description": "保留 payload/web 与 ui.entry",
                "execution_id": "exec-1",
                "code_review_instruction": "完成后加载 code-review 技能。"
            }),
            "wb_dev_ticket_finish",
        ),
    ];
    for (name, extra, expected) in cases {
        let mut variables = json!({
            "project_id": "p-self-ui-prompt",
            "requirement_id": "req-0001",
            "effort": "self-ui-effort",
            "feedback": ""
        });
        for (key, value) in extra.as_object().expect("extra variables") {
            variables[key.as_str()] = value.clone();
        }
        let rendered = call_ok(
            &wb,
            &host,
            "wb_prompt_render",
            json!({"name": name, "variables": variables}),
        );
        let prompt = rendered["prompt"].as_str().expect("self-ui prompt");
        assert!(prompt.contains("自带 UI"), "{name}: {prompt}");
        assert!(prompt.contains("package/payload/web"), "{name}: {prompt}");
        assert!(!prompt.contains("data-wx-id"), "{name}: {prompt}");
        assert!(!prompt.contains("{{"), "{name}: {prompt}");
        assert!(prompt.contains(expected), "{name}: {prompt}");
    }
    let prototype_error = call_err(
        &wb,
        &host,
        "wb_prompt_render",
        json!({
            "name": "prototype",
            "variables": {
                "project_id": "p-self-ui-prompt",
                "requirement_id": "req-0001",
                "effort": "self-ui-effort",
                "feedback": ""
            }
        }),
    );
    assert!(prototype_error.contains("自带 UI"), "{prototype_error}");
    let project = store::project(&paths, "p-self-ui-prompt").expect("self-ui project");
    let ticket = json!({"id": "t1", "title": "打包 WebASM", "description": "保留 UI"});
    let dev_prompt = super::dev::dev_prompt(
        &wb,
        &project,
        &ticket,
        "exec-1",
        "self-ui-effort",
        Some("req-0001"),
        &workspace,
        false,
    )
    .expect("self-ui dev prompt");
    assert!(dev_prompt.contains("自带 UI"), "{dev_prompt}");
    assert!(dev_prompt.contains("package/payload/web"), "{dev_prompt}");
    assert!(!dev_prompt.contains("data-wx-id"), "{dev_prompt}");
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn grouped_questions_become_one_decision_and_one_writeback() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "question-group");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"].as_str().expect("session id").to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{"id": "local", "label": "本地"}, {"id": "remote", "label": "远端"}]
        }),
    );
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "features",
            "sourceMessageIndex": 1,
            "ordinal": 2,
            "title": "启用功能",
            "multiple": true,
            "options": [{"id": "logs", "label": "日志"}, {"id": "metrics", "label": "指标"}]
        }),
    );
    call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let rows: Vec<Value> = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["source"] == json!("agent.question"))
        .cloned()
        .collect();
    assert_eq!(rows.len(), 1, "two questions in one turn must open one Decision: {listed}");
    let decision = &rows[0];
    let questions = decision["questions"].as_array().expect("questions");
    assert_eq!(questions.len(), 2);
    assert_eq!(decision["links"]["interaction_group_key"].as_str().is_some(), true);
    assert_eq!(decision["links"]["interactions"].as_array().unwrap().len(), 2);
    let decision_id = decision["id"].as_str().expect("decision id").to_string();
    let key1 = questions[0]["key"].as_str().expect("key1").to_string();
    let key2 = questions[1]["key"].as_str().expect("key2").to_string();
    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({
            "project_id": "p1",
            "id": decision_id,
            "source": "human",
            "answer": {"answers": [
                {"key": key1, "selected": ["remote"], "free_text": "补充：先本地验证"},
                {"key": key2, "selected": [], "free_text": "只要日志"}
            ]}
        }),
    );
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1"}),
    );
    let resolved_decision = resolved["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("resolved decision");
    assert_eq!(
        resolved_decision["answer"]["answers"][0]["free_text"],
        json!("补充：先本地验证")
    );
    assert_eq!(
        resolved_decision["answer"]["answers"][1]["selected"],
        json!([])
    );
    assert_eq!(
        resolved_decision["answer"]["answers"][1]["free_text"],
        json!("只要日志")
    );
    call_ok(
        &wb,
        &host,
        "wb_agent_apply_decision",
        json!({"project_id": "p1", "decision_id": decision_id}),
    );
    let chat = agent
        .calls()
        .into_iter()
        .rev()
        .find(|(capability, _)| capability == "chat")
        .expect("chat writeback");
    let responses = chat.1["interaction_responses"].as_array().expect("responses");
    assert_eq!(responses.len(), 2, "{chat:?}");
    assert_eq!(responses[0]["interactionId"], json!("deploy"));
    assert_eq!(responses[0]["selected"], json!(["remote"]));
    assert_eq!(responses[0]["freeText"], json!("补充：先本地验证"));
    assert_eq!(responses[1]["interactionId"], json!("features"));
    assert_eq!(responses[1]["selected"], json!([]));
    assert_eq!(responses[1]["freeText"], json!("只要日志"));
    let after = call_ok(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "execution_id": execution_id}),
    );
    let audit = after["execution"]["interaction_audit"].as_array().expect("audit");
    assert_eq!(
        audit
            .iter()
            .filter(|entry| entry["decision_id"] == json!(decision_id))
            .count(),
        2
    );
    let again = call_ok(
        &wb,
        &host,
        "wb_agent_apply_decision",
        json!({"project_id": "p1", "decision_id": decision_id}),
    );
    assert_eq!(again["already_applied"], json!(true));
}

#[test]
fn agent_execution_watch_retries_failed_interaction_writeback() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "interaction-retry");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{"id": "local", "label": "本地"}, {"id": "remote", "label": "远端"}]
        }),
    );
    super::agent::question_event(
        &wb,
        &json!({"session_id": session_id, "event": "requested"}),
    )
    .expect("question requested");
    let listed = super::decisions::list(&paths, &json!({"project_id": "p1"})).expect("decisions");
    let decision_id = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .and_then(|row| row["id"].as_str())
        .expect("decision id")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "remote", "source": "human"}),
    );
    // 第一轮回写时 agent 正忙：watcher 不能把该 decision 标记为已处理而放弃重试。
    agent.fail_chat_on_call(1);
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 5,
            "max_rounds": 200
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let mut applied = false;
    for _ in 0..400 {
        let after = call_ok(
            &wb,
            &host,
            "wb_agent_execution_get",
            json!({"project_id": "p1", "execution_id": execution_id}),
        );
        if after["execution"]["interaction_audit"]
            .as_array()
            .is_some_and(|audit| {
                audit.iter().any(|entry| {
                    entry["decision_id"] == json!(decision_id)
                        && entry["applied"] == json!(true)
                })
            })
        {
            applied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(applied, "watcher did not retry the failed interaction writeback");
    let mut task = Value::Null;
    for _ in 0..400 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        if task["task"]["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["task"]["state"], json!("completed"), "{task}");
    assert!(task["task"]["result"]["stopped"] == json!("idle"), "{task}");
}

#[test]
fn question_event_cancels_decision_answered_outside_webxui() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "question-direct");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{"id": "local", "label": "本地"}]
        }),
    );
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "requested" }),
    )
    .expect("question requested");
    let decision_id = {
        let rows = super::decisions::list(&paths, &json!({"project_id": "p1"}))
            .expect("decisions");
        let row = rows["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["source"] == json!("agent.question"))
            .expect("question decision");
        assert_eq!(row["status"], json!("pending"));
        row["id"].as_str().expect("id").to_string()
    };
    // 模拟用户直接去 agent UI 回答了问题：pending_interactions 变空。
    agent
        .state
        .lock()
        .unwrap()
        .interactions
        .retain(|row| row["session_id"].as_str() != Some(session_id.as_str()));
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "resolved" }),
    )
    .expect("question resolved");
    let rows = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions");
    let row = rows["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .expect("decision");
    assert_eq!(row["status"], json!("cancelled"), "{row}");
    let execution = call_ok(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "execution_id": execution_id}),
    );
    assert_eq!(execution["pending_interactions"], json!([]));
}

#[test]
fn question_event_resolves_decision_answered_in_agent() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "question-agent-answer");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{"id": "local", "label": "本地"}, {"id": "remote", "label": "远端"}]
        }),
    );
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "requested" }),
    )
    .expect("question requested");
    let decision_id = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .and_then(|row| row["id"].as_str())
        .expect("decision id")
        .to_string();
    // 模拟用户直接在 agent UI 里作答：问题从 pending 消失，回答写进 transcript。
    agent
        .state
        .lock()
        .unwrap()
        .interactions
        .retain(|row| row["session_id"].as_str() != Some(session_id.as_str()));
    agent.push_interaction_response_free_text(
        &session_id,
        1,
        "deploy",
        "直接在 agent 里填写自己的想法",
    );
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "resolved" }),
    )
    .expect("question resolved");
    let row = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .cloned()
        .expect("decision");
    assert_eq!(row["status"], json!("resolved"), "{row}");
    assert_eq!(row["answer"]["answers"][0]["selected"], json!([]), "{row}");
    assert_eq!(
        row["answer"]["answers"][0]["free_text"],
        json!("直接在 agent 里填写自己的想法"),
        "{row}"
    );
}

#[test]
fn question_event_backfills_cancelled_decision_answered_in_agent() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "question-backfill");
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 7,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{"id": "local", "label": "本地"}, {"id": "remote", "label": "远端"}]
        }),
    );
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "requested" }),
    )
    .expect("question requested");
    let decision_id = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .and_then(|row| row["id"].as_str())
        .expect("decision id")
        .to_string();
    agent
        .state
        .lock()
        .unwrap()
        .interactions
        .retain(|row| row["session_id"].as_str() != Some(session_id.as_str()));
    // 旧逻辑先 cancel；回答已写进 transcript，下一轮事件/对账应回填成 resolved。
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "resolved" }),
    )
    .expect("question cancelled");
    agent.push_interaction_response(&session_id, 7, "deploy", &["remote"]);
    super::agent::question_event(
        &wb,
        &json!({ "session_id": session_id, "event": "resolved" }),
    )
    .expect("question backfilled");
    let row = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .cloned()
        .expect("decision");
    assert_eq!(row["status"], json!("resolved"), "{row}");
    assert_eq!(row["answer"]["answers"][0]["selected"], json!(["remote"]), "{row}");
}

#[test]
fn question_event_requested_ensures_watch_and_auto_answer_writes_back() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["development"], "mode": "recommended" }
            }
        }),
    );
    let opened = open_execution(&wb, &host, "question-event-watch");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }, { "id": "remote", "label": "远端" }],
            "recommendation": { "selected": ["local"] }
        }),
    );
    super::agent::question_event(
        &wb,
        &json!({"session_id": session_id, "event": "requested"}),
    )
    .expect("question requested");
    let listed = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions");
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .expect("question decision");
    let decision_id = decision["id"].as_str().expect("decision id").to_string();
    assert_eq!(decision["status"], json!("resolved"), "{decision}");
    assert_eq!(decision["resolution"]["source"], json!("ai"), "{decision}");

    let tasks = wb.tasks_list().expect("tasks");
    let watch_task = tasks["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|task| {
            task["kind"] == json!("workbench.approval-watch")
                && task["idempotency_key"] == json!(format!("watch:{execution_id}"))
        })
        .cloned()
        .expect("question requested event must ensure a watcher");
    let task_id = watch_task["id"].as_str().expect("task id").to_string();

    let mut applied = false;
    for _ in 0..400 {
        let got = call_ok(
            &wb,
            &host,
            "wb_agent_execution_get",
            json!({"project_id": "p1", "execution_id": execution_id}),
        );
        if got["execution"]["interaction_audit"]
            .as_array()
            .is_some_and(|audit| {
                audit.iter().any(|entry| {
                    entry["decision_id"] == json!(decision_id)
                        && entry["applied"] == json!(true)
                })
            })
        {
            applied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(applied, "event watcher did not write the auto answer back to the agent");
    assert!(
        agent.calls().iter().any(|(capability, arguments)| {
            capability == "chat" && arguments.get("interaction_responses").is_some()
        }),
        "auto answer must be delivered through agent.chat interaction_responses"
    );
    let mut task = Value::Null;
    for _ in 0..400 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
}

#[test]
fn question_event_after_completed_watch_starts_new_watcher_generation() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["development"], "mode": "recommended" }
            }
        }),
    );
    let opened = open_execution(&wb, &host, "watch-generation");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_running(&session_id, false);
    let first = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 5,
            "max_rounds": 1
        }),
    );
    let first_task = first["task_id"].as_str().expect("first task").to_string();
    let mut first_state = Value::Null;
    for _ in 0..200 {
        first_state =
            call_ok(&wb, &host, "wb_tasks_get", json!({"id": first_task}))["task"].clone();
        if first_state["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(first_state["state"], json!("completed"), "{first_state}");

    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "after-watch",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "旧 watcher 结束后的新问题",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }],
            "recommendation": { "selected": ["local"] }
        }),
    );
    super::agent::question_event(
        &wb,
        &json!({"session_id": session_id, "event": "requested"}),
    )
    .expect("question requested after completed watch");
    let decision = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .cloned()
        .expect("question decision");
    let decision_id = decision["id"].as_str().expect("decision id").to_string();
    let mut applied = false;
    for _ in 0..400 {
        let got = call_ok(
            &wb,
            &host,
            "wb_agent_execution_get",
            json!({"project_id": "p1", "execution_id": execution_id}),
        );
        if got["execution"]["interaction_audit"]
            .as_array()
            .is_some_and(|audit| {
                audit.iter().any(|entry| {
                    entry["decision_id"] == json!(decision_id)
                        && entry["applied"] == json!(true)
                })
            })
        {
            applied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(applied, "new question must be written back by a new watcher generation");
    let tasks = wb.tasks_list().expect("tasks");
    let watches: Vec<Value> = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|task| {
            task["kind"] == json!("workbench.approval-watch")
                && task["idempotency_key"]
                    .as_str()
                    .is_some_and(|key| key.starts_with(&format!("watch:{execution_id}")))
        })
        .cloned()
        .collect();
    assert!(watches.len() >= 2, "{watches:?}");
    assert!(watches.iter().any(|task| {
        task["id"] == json!(first_task)
            && task["idempotency_key"] == json!(format!("watch:{execution_id}"))
    }));
    assert!(watches.iter().any(|task| {
        task["id"] != json!(first_task)
            && task["idempotency_key"]
                .as_str()
                .is_some_and(|key| key.starts_with(&format!("watch:{execution_id}:")))
    }), "{watches:?}");
}

#[test]
fn watch_skips_question_decision_already_answered_removed_from_agent_pending() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "watch-skip-answered");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "old",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "旧问题",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }, { "id": "remote", "label": "远端" }]
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let old_decision = checked["results"][0]["decision_id"]
        .as_str()
        .expect("old decision")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({
            "project_id": "p1",
            "id": old_decision,
            "answer": "local",
            "source": "human"
        }),
    );
    // 模拟已在 Agent 面板手工回答旧问题：transcript 有回答，pending 已消失。
    {
        let mut state = agent.state.lock().unwrap();
        state
            .interactions
            .retain(|row| row["interactionId"].as_str() != Some("old"));
    }
    agent.push_interaction_response(&session_id, 1, "old", &["local"]);

    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "new",
            "sourceMessageIndex": 2,
            "ordinal": 1,
            "title": "新问题",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }, { "id": "remote", "label": "远端" }]
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let new_decision = checked["results"][0]["decision_id"]
        .as_str()
        .expect("new decision")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({
            "project_id": "p1",
            "id": new_decision,
            "answer": "remote",
            "source": "human"
        }),
    );
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 5,
            "max_rounds": 100
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let mut task = Value::Null;
    for _ in 0..400 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    let got = call_ok(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "execution_id": execution_id}),
    );
    let audit = got["execution"]["interaction_audit"]
        .as_array()
        .expect("audit");
    assert!(audit.iter().any(|entry| {
        entry["decision_id"] == json!(new_decision) && entry["applied"] == json!(true)
    }), "{audit:?}");
    assert!(audit.iter().all(|entry| entry["decision_id"] != json!(old_decision)), "{audit:?}");
    let chat_arguments: Vec<Value> = agent
        .calls()
        .into_iter()
        .filter(|(capability, _)| capability == "chat")
        .filter_map(|(_, arguments)| arguments.get("interaction_responses").cloned())
        .collect();
    assert!(chat_arguments.iter().any(|responses| {
        responses
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["interactionId"] == json!("new")))
    }), "{chat_arguments:?}");
    assert!(chat_arguments.iter().all(|responses| {
        responses
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["interactionId"] != json!("old")))
    }), "already answered interaction must not be re-sent: {chat_arguments:?}");
}

#[test]
fn watch_sends_only_still_pending_interactions_of_grouped_decision() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "watch-partial-group");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "group-a",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "第一问",
            "multiple": false,
            "options": [{ "id": "a", "label": "A" }]
        }),
    );
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "group-b",
            "sourceMessageIndex": 1,
            "ordinal": 2,
            "title": "第二问",
            "multiple": false,
            "options": [{ "id": "x", "label": "X" }, { "id": "y", "label": "Y" }]
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let decision_id = checked["results"][0]["decision_id"]
        .as_str()
        .expect("decision id")
        .to_string();
    {
        let mut state = agent.state.lock().unwrap();
        state
            .interactions
            .retain(|row| row["interactionId"].as_str() != Some("group-a"));
    }
    agent.push_interaction_response(&session_id, 1, "group-a", &["a"]);
    call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({
            "project_id": "p1",
            "id": decision_id,
            "source": "human",
            "answer": {
                "answers": [
                    {
                        "interaction_id": "group-a",
                        "source_message_index": 1,
                        "ordinal": 1,
                        "selected": ["a"]
                    },
                    {
                        "interaction_id": "group-b",
                        "source_message_index": 1,
                        "ordinal": 2,
                        "selected": ["y"]
                    }
                ]
            }
        }),
    );
    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 5,
            "max_rounds": 100
        }),
    );
    let task_id = watch["task_id"].as_str().expect("task id").to_string();
    let mut task = Value::Null;
    for _ in 0..400 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    let got = call_ok(
        &wb,
        &host,
        "wb_agent_execution_get",
        json!({"project_id": "p1", "execution_id": execution_id}),
    );
    let audit = got["execution"]["interaction_audit"]
        .as_array()
        .expect("audit");
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert_eq!(audit[0]["interaction_id"], json!("group-b"), "{audit:?}");
    let responses: Vec<Value> = agent
        .calls()
        .into_iter()
        .filter(|(capability, _)| capability == "chat")
        .filter_map(|(_, arguments)| arguments.get("interaction_responses").cloned())
        .collect();
    assert!(responses.iter().any(|rows| {
        rows.as_array().is_some_and(|rows| {
            rows.len() == 1 && rows[0]["interactionId"] == json!("group-b")
        })
    }), "{responses:?}");
    assert!(responses.iter().all(|rows| {
        rows.as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["interactionId"] != json!("group-a")))
    }), "already answered group member must not be re-sent: {responses:?}");
}

#[test]
fn flow_stop_cancels_timestamped_watcher_generation() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "requirement_id": "req-stop-gen",
            "effort": "demo-app",
            "idempotency_key": "run-stop-gen-requirement"
        }),
    );
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_running(&session_id, false);
    let first = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 5,
            "max_rounds": 1
        }),
    );
    let first_task = first["task_id"].as_str().expect("first task").to_string();
    for _ in 0..200 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": first_task}));
        if got["task"]["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    agent.set_running(&session_id, true);
    let second = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 60_000,
            "max_rounds": 50
        }),
    );
    let second_task = second["task_id"].as_str().expect("second task").to_string();
    assert_ne!(first_task, second_task);
    let run = json!({
        "run_id": "run-stop-gen",
        "flow": "webxui.workbench.pipeline",
        "status": "cancelled",
        "input": {
            "project_id": "p1",
            "requirement_id": "req-stop-gen",
            "effort": "demo-app"
        }
    });
    super::stop::apply_flow_stop(
        &wb,
        "run-stop-gen",
        &run,
        &json!({"status": "cancelled", "reason": "用户取消"}),
    )
    .expect("stop");
    let mut task = Value::Null;
    for _ in 0..200 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": second_task}))["task"].clone();
        if task["state"] == json!("cancelled") || task["state"] == json!("completed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("cancelled"), "{task}");
}

#[test]
fn recover_watches_includes_running_execution_waiting_for_answer() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = open_execution(&wb, &host, "recover-running");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let mut record = super::agent::load_execution(&paths, &execution_id).expect("execution");
    record["status"] = json!("running");
    super::agent::save_execution(&paths, &execution_id, &record).expect("save execution");
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "recover-question",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "重启恢复时仍待回答",
            "multiple": false,
            "options": []
        }),
    );
    let recovered = super::recover_watches(&wb).expect("recover");
    let entry = recovered["recovered"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["execution_id"] == json!(execution_id))
        .cloned()
        .unwrap_or_else(|| panic!("running execution not recovered: {recovered}"));
    let task_id = entry["task_id"].as_str().expect("task id").to_string();
    let tasks = wb.tasks_list().expect("tasks");
    assert!(tasks["tasks"].as_array().unwrap().iter().any(|task| {
        task["id"] == json!(task_id)
            && task["idempotency_key"] == json!(format!("watch:{execution_id}"))
    }), "{tasks}");
    let _ = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
}

#[test]
fn question_resolved_replaces_ai_decision_with_manual_agent_answer() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["development"], "mode": "recommended" }
            }
        }),
    );
    let opened = open_execution(&wb, &host, "question-auto-override");
    let execution_id = opened["execution"]["id"]
        .as_str()
        .expect("execution id")
        .to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 3,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }, { "id": "remote", "label": "远端" }],
            "recommendation": { "selected": ["local"] }
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({"project_id": "p1", "execution_id": execution_id, "apply": true}),
    );
    let decision_id = checked["results"][0]["decision_id"]
        .as_str()
        .expect("decision id")
        .to_string();
    {
        let mut state = agent.state.lock().unwrap();
        state
            .interactions
            .retain(|row| row["session_id"].as_str() != Some(session_id.as_str()));
    }
    // Agent UI 的手工回答与自动推荐不同，且已写入 transcript。
    agent.push_interaction_response_details(
        &session_id,
        3,
        "deploy",
        &["remote"],
        Some("我在面板里改成远端"),
    );
    super::agent::question_event(
        &wb,
        &json!({"session_id": session_id, "event": "resolved"}),
    )
    .expect("question resolved");
    let row = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .cloned()
        .expect("decision");
    assert_eq!(row["status"], json!("resolved"), "{row}");
    assert_eq!(row["resolution"]["source"], json!("human"), "{row}");
    assert!(
        row["resolution"]["rationale"]
            .as_str()
            .unwrap_or("")
            .contains("覆盖自动审批"),
        "{row}"
    );
    assert_eq!(
        row["answer"]["answers"][0]["selected"],
        json!(["remote"]),
        "{row}"
    );
    assert_eq!(
        row["answer"]["answers"][0]["free_text"],
        json!("我在面板里改成远端"),
        "{row}"
    );
    assert!(
        row["history"]
            .as_array()
            .is_some_and(|history| history.iter().any(|entry| {
                entry["status"] == json!("pending")
                    && entry["previous_status"] == json!("resolved")
            }) && history.iter().any(|entry| entry["source"] == json!("human"))),
        "manual override must be auditable in history: {row}"
    );

    let revision = row["revision"].clone();
    super::agent::question_event(
        &wb,
        &json!({"session_id": session_id, "event": "resolved"}),
    )
    .expect("second reconciliation");
    let again = super::decisions::list(&paths, &json!({"project_id": "p1"}))
        .expect("decisions")["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(decision_id))
        .cloned()
        .expect("decision");
    assert_eq!(again["resolution"]["source"], json!("human"), "{again}");
    assert_eq!(again["revision"], revision, "same manual answer must be idempotent: {again}");
}

fn needs_triage_bug_snapshot(effort: &str) -> Value {
    let mut snapshot = deck_snapshot(
        effort,
        Some("# spec"),
        &[(1, "上传失败且没有 UI 入口", "todo", &[], None)],
    );
    let issue = &mut snapshot["efforts"][0]["issues"][0];
    issue["type"] = json!("bug");
    issue["labels"] = json!(["bug", "needs-triage"]);
    snapshot
}

fn wait_for_agent_call(agent: &FakeAgent, capability: &str, previous: usize) {
    for _ in 0..300 {
        let count = agent
            .calls()
            .iter()
            .filter(|(name, _)| name == capability)
            .count();
        if count > previous {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for agent call {capability}");
}

#[test]
fn needs_triage_bug_rejects_implement_and_triage_starts_main_workspace_session() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker =
        FakeTracker::seeded(needs_triage_bug_snapshot("demo-app"));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let error = call_err(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert!(error.contains("需要先分诊"), "{error}");

    let triaged = call_ok(
        &wb,
        &host,
        "wb_work_item_triage",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert_eq!(triaged["dispatched"], json!(true), "{triaged}");
    let execution = &triaged["execution"];
    let execution_id = execution["id"].as_str().expect("execution id").to_string();
    let session_id = execution["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    assert_eq!(execution["stage"], json!("triage"), "{execution}");
    assert_eq!(execution["workspace"], json!(workspace.to_string_lossy()), "{execution}");
    assert!(execution["worktree_path"].is_null(), "{execution}");
    assert!(execution["worktree_key"].is_null(), "{execution}");
    assert_eq!(execution["status"], json!("running"), "{execution}");

    let calls = agent.calls();
    assert!(
        calls.iter().any(|(capability, arguments)| {
            capability == "session_new"
                && arguments["active"] == json!(false)
                && arguments["preset"] == json!("webxui")
                && arguments["workspace"] == json!(workspace.to_string_lossy())
        }),
        "triage session must use main workspace and webxui preset: {calls:?}"
    );
    assert!(
        calls.iter().any(|(capability, arguments)| {
            capability == "chat" && arguments["session_id"] == json!(session_id)
        }),
        "triage prompt must be dispatched to the created session: {calls:?}"
    );
    let triage_prompt = calls
        .iter()
        .rev()
        .find_map(|(capability, arguments)| {
            (capability == "chat")
                .then(|| arguments["prompt"].as_str())
                .flatten()
        })
        .expect("triage prompt");
    assert!(triage_prompt.contains("缺陷分诊（只读预检）"), "{triage_prompt}");
    assert!(triage_prompt.contains("needs-triage"), "{triage_prompt}");
    assert!(triage_prompt.contains("ready-for-agent"), "{triage_prompt}");
    assert!(triage_prompt.contains("deck_issue_patch"), "{triage_prompt}");
    assert!(triage_prompt.contains(&execution_id), "{triage_prompt}");

    let ticket = call_ok(
        &wb,
        &host,
        "wb_work_item_get",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    )["ticket"]
        .clone();
    assert_eq!(ticket["status"], json!("todo"), "{ticket}");
    assert!(ticket["labels"]
        .as_array()
        .is_some_and(|labels| labels.contains(&json!("needs-triage"))));
    assert_eq!(ticket["triage_running"], json!(true), "{ticket}");
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let listed_ticket = listed["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!("1"))
        .expect("listed ticket");
    assert_eq!(listed_ticket["triage_running"], json!(true), "{listed_ticket}");

    let tasks = wb.tasks_list().expect("tasks");
    let followup = tasks["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|task| {
            task["kind"] == json!("workbench.triage-followup")
                && task["idempotency_key"]
                    .as_str()
                    .is_some_and(|key| key.starts_with("triage-followup:p1:demo-app:1:"))
        })
        .cloned()
        .expect("triage follow-up task");
    assert_eq!(followup["state"], json!("running"), "{followup}");
    let task_id = followup["id"].as_str().expect("task id").to_string();

    let again_implement = call_err(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert!(again_implement.contains("正在自动分诊"), "{again_implement}");
    let again_triage = call_err(
        &wb,
        &host,
        "wb_work_item_triage",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert!(again_triage.contains("正在自动分诊"), "{again_triage}");
    let cancelled = call_ok(
        &wb,
        &host,
        "wb_tasks_cancel",
        json!({"id": task_id}),
    );
    assert_eq!(cancelled["cancelled"], json!(true), "{cancelled}");
    let record = super::agent::load_execution(&paths, &execution_id).expect("execution");
    assert_eq!(record["stage"], json!("triage"));
}

#[test]
fn triage_followup_auto_implements_after_agent_marks_ready() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker =
        FakeTracker::seeded(needs_triage_bug_snapshot("demo-app"));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    let triaged = call_ok(
        &wb,
        &host,
        "wb_work_item_triage",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let triage_execution = triaged["execution"]["id"]
        .as_str()
        .expect("triage execution")
        .to_string();
    assert!(
        triaged["execution"]["serial_session"] != json!(true),
        "triage must not occupy a serial development lane: {triaged}"
    );
    let triage_session = triaged["execution"]["session_id"]
        .as_str()
        .expect("triage session")
        .to_string();
    agent.set_active_session(&triage_session);
    let task_id = triaged["task_id"]
        .as_str()
        .expect("task id")
        .to_string();
    let before = agent
        .calls()
        .iter()
        .filter(|(name, _)| name == "session_status")
        .count();
    wait_for_agent_call(&agent, "session_status", before);
    std::thread::sleep(Duration::from_millis(100));

    // 模拟分诊 Agent 用顶层 deck_issue_patch 更新标签并写分诊记录。
    tracker
        .issue_patch(json!({
            "key": "1",
            "removeLabels": ["needs-triage"],
            "addLabels": ["ready-for-agent"],
            "comment": "复现明确，验收与依赖已补齐。"
        }))
        .expect("mark triaged");
    agent.set_running(&triage_session, false);
    wb.notify_wake();

    let mut task = Value::Null;
    for _ in 0..1000 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["outcome"], json!("implemented"), "{task}");
    assert_eq!(
        task["result"]["triage_execution"],
        json!(triage_execution),
        "{task}"
    );

    let triage = super::agent::load_execution(&paths, &triage_execution).expect("triage");
    assert_eq!(triage["status"], json!("completed"), "{triage}");
    assert_eq!(triage["triage_outcome"], json!("implemented"), "{triage}");
    let dev_executions: Vec<Value> = super::agent::list_executions(&paths)
        .into_iter()
        .filter(|record| {
            record["stage"] == json!("development")
                && record["ticket_id"] == json!("1")
                && record["effort"] == json!("demo-app")
        })
        .collect();
    assert_eq!(dev_executions.len(), 1, "{dev_executions:?}");
    let dev = &dev_executions[0];
    assert_eq!(dev["status"], json!("running"), "{dev}");
    assert_eq!(
        dev["serial_session"],
        json!(true),
        "triage itself must not occupy the serial lane; implementation may enter it: {dev}"
    );
    let worktree = dev["worktree_path"].as_str().expect("worktree");
    assert!(worktree.contains(".worktrees"), "{worktree}");
    assert_ne!(worktree, workspace.to_string_lossy(), "{dev}");
    assert_ne!(dev["session_id"], json!(triage_session), "{dev}");
    let ticket = call_ok(
        &wb,
        &host,
        "wb_work_item_get",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    )["ticket"]
        .clone();
    assert_eq!(ticket["status"], json!("doing"), "{ticket}");
    assert!(ticket["labels"]
        .as_array()
        .is_some_and(|labels| labels.contains(&json!("ready-for-agent"))
            && !labels.contains(&json!("needs-triage"))));
    let calls = agent.calls();
    assert!(
        calls.iter().any(|(capability, arguments)| {
            capability == "session_switch" && arguments["session_id"] == dev["session_id"]
        }),
        "implemented handoff must switch the active Agent session to development: {calls:?}"
    );
    assert!(
        calls.iter().any(|(capability, arguments)| {
            capability == "session_archive" && arguments["session_id"] == json!(triage_session)
        }),
        "completed triage session must be archived: {calls:?}"
    );
    let state = agent.state.lock().unwrap();
    assert_eq!(
        state.active.as_deref(),
        dev["session_id"].as_str(),
        "development session must be active after handoff"
    );
    assert_eq!(
        state.sessions[&triage_session]["archived"],
        json!(true),
        "triage session must be archived after handoff"
    );
}

#[test]
fn triage_followup_waits_for_pending_question_and_keeps_needs_triage_without_ready() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker =
        FakeTracker::seeded(needs_triage_bug_snapshot("demo-app"));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let triaged = call_ok(
        &wb,
        &host,
        "wb_work_item_triage",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let triage_execution = triaged["execution"]["id"]
        .as_str()
        .expect("triage execution")
        .to_string();
    let triage_session = triaged["execution"]["session_id"]
        .as_str()
        .expect("triage session")
        .to_string();
    let task_id = triaged["task_id"]
        .as_str()
        .expect("task id")
        .to_string();
    let before = agent
        .calls()
        .iter()
        .filter(|(name, _)| name == "session_status")
        .count();
    wait_for_agent_call(&agent, "session_status", before);
    std::thread::sleep(Duration::from_millis(100));

    agent.push_interaction(
        &triage_session,
        json!({
            "kind": "question",
            "interactionId": "triage-needs-info",
            "sourceMessageIndex": 2,
            "ordinal": 1,
            "title": "上传目标与验收凭据由谁提供？",
            "multiple": false,
            "options": []
        }),
    );
    // 即便分诊 Agent 误移除了 needs-triage 而没有加 ready-for-agent，
    // 后端也必须按契约恢复待分诊标签，保证可以重新分诊。
    tracker
        .issue_patch(json!({
            "key": "1",
            "removeLabels": ["needs-triage"],
            "comment": "模拟未通过分诊却误删待分诊标签"
        }))
        .expect("remove needs-triage without ready");
    std::thread::sleep(Duration::from_millis(150));
    let pending_task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}))["task"].clone();
    assert_eq!(pending_task["state"], json!("running"), "{pending_task}");
    assert!(
        super::agent::list_executions(&paths).iter().all(|record| {
            !(record["stage"] == json!("development") && record["ticket_id"] == json!("1"))
        }),
        "pending triage question must block automatic implementation"
    );

    // 问题回答后 Agent 仍未标 ready：任务结束但保留 needs-triage，不自动实施。
    {
        let mut state = agent.state.lock().unwrap();
        state
            .interactions
            .retain(|row| row["session_id"].as_str() != Some(triage_session.as_str()));
    }
    agent.set_running(&triage_session, false);
    wb.notify_wake();
    let mut task = Value::Null;
    for _ in 0..1000 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["outcome"], json!("needs-human"), "{task}");
    let triage = super::agent::load_execution(&paths, &triage_execution).expect("triage");
    assert_eq!(triage["status"], json!("completed"), "{triage}");
    assert_eq!(triage["triage_outcome"], json!("needs-human"), "{triage}");
    let ticket = call_ok(
        &wb,
        &host,
        "wb_work_item_get",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    )["ticket"]
        .clone();
    assert_eq!(ticket["status"], json!("todo"), "{ticket}");
    assert_eq!(ticket["triage_running"], json!(false), "{ticket}");
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let listed_ticket = listed["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!("1"))
        .expect("listed ticket");
    assert_eq!(listed_ticket["triage_running"], json!(false), "{listed_ticket}");
    assert!(ticket["labels"]
        .as_array()
        .is_some_and(|labels| labels.contains(&json!("needs-triage"))
            && !labels.contains(&json!("ready-for-agent"))));
    assert!(super::agent::list_executions(&paths)
        .iter()
        .all(|record| record["stage"] != json!("development")));
    let error = call_err(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert!(error.contains("需要先分诊"), "{error}");
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_archive" && arguments["session_id"] == json!(triage_session)
    }), "non-active triage session should be archived on needs-human completion");
}

#[test]
fn recover_watches_restarts_running_triage_followup_and_auto_implements() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(needs_triage_bug_snapshot("demo-app"));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    let dirty = workspace.join("wip-from-triage.txt");
    fs::write(&dirty, "keep uncommitted main workspace change\n").expect("dirty main workspace");
    let (triage_execution, triage_session) = open_running_triage_execution(
        &wb,
        &host,
        &workspace,
        "triage-recover-followup",
    );
    assert!(wb.tasks_list().expect("tasks")["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|task| task["kind"] != json!("workbench.triage-followup")));

    let recovered = super::recover_watches(&wb).expect("recover");
    let followup_task_id = recovered["recovered"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["execution_id"] == json!(triage_execution) && row["followup_task_id"].is_string()
        })
        .and_then(|row| row["followup_task_id"].as_str())
        .expect("recovered triage followup task")
        .to_string();
    let tasks = wb.tasks_list().expect("tasks");
    assert!(tasks["tasks"].as_array().unwrap().iter().any(|task| {
        task["id"] == json!(followup_task_id)
            && task["kind"] == json!("workbench.triage-followup")
            && task["state"] == json!("running")
    }), "{tasks}");

    tracker
        .issue_patch(json!({
            "key": "1",
            "removeLabels": ["needs-triage"],
            "addLabels": ["ready-for-agent"],
            "comment": "重启恢复后继续自动实施。"
        }))
        .expect("mark triaged");
    agent.set_running(&triage_session, false);
    wb.notify_wake();
    let mut task = Value::Null;
    for _ in 0..1500 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": followup_task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["outcome"], json!("implemented"), "{task}");
    let triage = super::agent::load_execution(&paths, &triage_execution).expect("triage");
    assert_eq!(triage["status"], json!("completed"), "{triage}");
    assert_eq!(triage["triage_outcome"], json!("implemented"), "{triage}");
    let development: Vec<Value> = super::agent::list_executions(&paths)
        .into_iter()
        .filter(|record| {
            record["stage"] == json!("development")
                && record["ticket_id"] == json!("1")
                && record["effort"] == json!("demo-app")
        })
        .collect();
    assert_eq!(development.len(), 1, "{development:?}");
    let worktree = development[0]["worktree_path"].as_str().expect("worktree");
    assert!(worktree.contains(".worktrees"), "{worktree}");
    assert_ne!(worktree, workspace.to_string_lossy(), "{development:?}");
    assert_eq!(
        fs::read_to_string(&dirty).expect("dirty main workspace preserved"),
        "keep uncommitted main workspace change\n"
    );
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_archive" && arguments["session_id"] == json!(triage_session)
    }));
}

#[test]
fn recover_watches_restarts_running_triage_followup_and_marks_needs_human() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(needs_triage_bug_snapshot("demo-app"));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let (triage_execution, triage_session) = open_running_triage_execution(
        &wb,
        &host,
        &workspace,
        "triage-recover-needs-human",
    );
    let recovered = super::recover_watches(&wb).expect("recover");
    let followup_task_id = recovered["recovered"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["execution_id"] == json!(triage_execution) && row["followup_task_id"].is_string()
        })
        .and_then(|row| row["followup_task_id"].as_str())
        .expect("recovered triage followup task")
        .to_string();
    agent.set_running(&triage_session, false);
    wb.notify_wake();
    let mut task = Value::Null;
    for _ in 0..1500 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": followup_task_id}))["task"].clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["outcome"], json!("needs-human"), "{task}");
    let triage = super::agent::load_execution(&paths, &triage_execution).expect("triage");
    assert_eq!(triage["status"], json!("completed"), "{triage}");
    assert_eq!(triage["triage_outcome"], json!("needs-human"), "{triage}");
    assert!(super::agent::list_executions(&paths)
        .iter()
        .all(|record| record["stage"] != json!("development")));
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_archive" && arguments["session_id"] == json!(triage_session)
    }));
}

#[test]
fn recover_triage_followup_reuses_manual_development_and_closes_triage() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(needs_triage_bug_snapshot("demo-app"));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_rename",
        json!({"project_id": "p1", "title": "Demo App", "fast_mode": true}),
    );
    let triaged = call_ok(
        &wb,
        &host,
        "wb_work_item_triage",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let triage_execution = triaged["execution"]["id"]
        .as_str()
        .expect("triage execution")
        .to_string();
    let triage_session = triaged["execution"]["session_id"]
        .as_str()
        .expect("triage session")
        .to_string();
    let followup_task = triaged["task_id"].as_str().expect("task id").to_string();
    agent.set_active_session(&triage_session);
    call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": followup_task}));
    let mut cancelled = Value::Null;
    for _ in 0..200 {
        cancelled = call_ok(&wb, &host, "wb_tasks_get", json!({"id": followup_task}))["task"].clone();
        if cancelled["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(cancelled["state"], json!("cancelled"), "{cancelled}");

    tracker
        .issue_patch(json!({
            "key": "1",
            "removeLabels": ["needs-triage"],
            "addLabels": ["ready-for-agent"],
            "comment": "分诊已通过。"
        }))
        .expect("mark triaged");
    agent.set_running(&triage_session, false);
    let implemented = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let development_id = implemented["execution"]["id"]
        .as_str()
        .expect("development execution")
        .to_string();
    let development_session = implemented["execution"]["session_id"]
        .as_str()
        .expect("development session")
        .to_string();

    let recovered = super::recover_watches(&wb).expect("recover");
    let recovered_followup = recovered["recovered"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["execution_id"] == json!(triage_execution) && row["followup_task_id"].is_string()
        })
        .and_then(|row| row["followup_task_id"].as_str())
        .expect("recovered triage followup task")
        .to_string();
    let mut task = Value::Null;
    for _ in 0..1500 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": recovered_followup}))["task"]
            .clone();
        if task["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["outcome"], json!("implemented"), "{task}");
    assert_eq!(
        task["result"]["implementation"]["reused"],
        json!(true),
        "{task}"
    );
    let triage = super::agent::load_execution(&paths, &triage_execution).expect("triage");
    assert_eq!(triage["status"], json!("completed"), "{triage}");
    assert_eq!(triage["triage_outcome"], json!("implemented"), "{triage}");
    let development: Vec<Value> = super::agent::list_executions(&paths)
        .into_iter()
        .filter(|record| {
            record["stage"] == json!("development")
                && record["ticket_id"] == json!("1")
                && record["effort"] == json!("demo-app")
        })
        .collect();
    assert_eq!(development.len(), 1, "{development:?}");
    assert_eq!(development[0]["id"], json!(development_id), "{development:?}");
    let calls = agent.calls();
    assert!(calls.iter().any(|(capability, arguments)| {
        capability == "session_switch" && arguments["session_id"] == json!(development_session)
    }), "{calls:?}");
    assert!(calls.iter().any(|(capability, arguments)| {
        capability == "session_archive" && arguments["session_id"] == json!(triage_session)
    }), "{calls:?}");
    let state = agent.state.lock().unwrap();
    assert_eq!(state.active.as_deref(), Some(development_session.as_str()));
    assert_eq!(state.sessions[&triage_session]["archived"], json!(true));
}

#[test]
fn dev_tick_has_no_workbench_fixed_concurrency_cap() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "票 1", "todo", &[], None),
            (2, "票 2", "todo", &[], None),
            (3, "票 3", "todo", &[], None),
            (4, "票 4", "todo", &[], None),
            (5, "票 5", "todo", &[], None),
        ],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let tick = super::dev::dev_tick_once(&wb, "p1").expect("tick");
    assert_eq!(tick["active"], json!(5), "{tick}");
    assert_eq!(tick["dispatched"], json!(["1", "2", "3", "4", "5"]), "{tick}");
    for number in 1..=5 {
        assert_eq!(tracker.ticket_status("demo-app", number), "claimed");
    }
}

#[test]
fn dev_tick_stops_dispatch_when_agent_rejects_concurrency() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    agent.fail_chat_on_call(2);
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "票 1", "todo", &[], None),
            (2, "票 2", "todo", &[], None),
            (3, "票 3", "todo", &[], None),
            (4, "票 4", "todo", &[], None),
            (5, "票 5", "todo", &[], None),
        ],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let tick = super::dev::dev_tick_once(&wb, "p1").expect("tick");
    assert_eq!(tick["dispatched"], json!(["1", "2"]), "{tick}");
    assert_eq!(tick["active"], json!(1), "{tick}");
    assert_eq!(tick["dispatch_errors"].as_array().unwrap().len(), 1, "{tick}");
    assert_eq!(tracker.ticket_status("demo-app", 1), "claimed");
    assert_eq!(tracker.ticket_status("demo-app", 2), "claimed");
    for number in 3..=5 {
        assert_eq!(tracker.ticket_status("demo-app", number), "todo");
    }
}

#[test]
fn dev_tick_dispatches_unlocked_tickets_concurrently_one_session_each() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A 基础", "todo", &[], None),
            (2, "B 并行", "todo", &[], None),
            (3, "C 下游", "todo", &[1], None),
        ],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = super::dev::dev_tick_once(&wb, "p1").expect("first tick");
    assert_eq!(first["done"], json!(false), "{first}");
    assert_eq!(first["active"], json!(2), "{first}");
    let sessions = first["sessions"].as_array().expect("sessions");
    assert_eq!(sessions.len(), 2, "only 1 and 2 are unlocked: {first}");
    let ticket_ids: Vec<&str> = sessions
        .iter()
        .filter_map(|row| row["ticket_id"].as_str())
        .collect();
    assert!(ticket_ids.contains(&"1") && ticket_ids.contains(&"2"));
    assert!(!ticket_ids.contains(&"3"));
    let session_ids: BTreeSet<&str> = sessions
        .iter()
        .filter_map(|row| row["session_id"].as_str())
        .collect();
    assert_eq!(session_ids.len(), 2);
    let chat_calls: Vec<Value> = agent
        .calls()
        .into_iter()
        .filter(|(capability, _)| capability == "chat")
        .map(|(_, arguments)| arguments)
        .collect();
    assert_eq!(chat_calls.len(), 2);
    for call in &chat_calls {
        let prompt = call["prompt"].as_str().expect("prompt");
        assert!(prompt.starts_with("/implement "), "{prompt}");
        assert!(prompt.contains("tdd") && prompt.contains("code-review"), "{prompt}");
    }
    let mut execution_by_ticket = BTreeMap::new();
    for session in sessions {
        let ticket_id = session["ticket_id"].as_str().expect("ticket").to_string();
        let execution_id = session["execution_id"].as_str().expect("exec").to_string();
        let session_id = session["session_id"].as_str().expect("session").to_string();
        execution_by_ticket.insert(ticket_id, (execution_id, session_id));
    }
    for ticket_id in ["1", "2"] {
        let (execution_id, _) = execution_by_ticket.get(ticket_id).expect("execution");
        call_ok(
            &wb,
            &host,
            "wb_dev_ticket_complete",
            json!({
                "project_id": "p1",
                "ticket_id": ticket_id,
                "execution_id": execution_id,
                "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
            }),
        );
    }
    for (_, session_id) in execution_by_ticket.values() {
        agent.set_running(session_id, false);
    }
    let second = super::dev::dev_tick_once(&wb, "p1").expect("second tick");
    assert_eq!(second["dispatched"], json!(["3"]), "{second}");
    let tickets = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let status = |id: &str| {
        tickets["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|ticket| ticket["id"] == json!(id))
            .and_then(|ticket| ticket["status"].as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(status("1"), "done");
    assert_eq!(status("2"), "done");
    assert_eq!(status("3"), "doing");
    let sessions = second["sessions"].as_array().expect("sessions");
    let c_session = sessions
        .iter()
        .find(|row| row["ticket_id"] == json!("3"))
        .expect("c session");
    let c_execution = c_session["execution_id"].as_str().expect("c exec").to_string();
    let c_session_id = c_session["session_id"].as_str().expect("c session").to_string();
    assert!(!session_ids.contains(c_session_id.as_str()), "c needs its own new session");
    call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "3",
            "execution_id": c_execution,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    agent.set_running(&c_session_id, false);
    assert_eq!(tracker.ticket_status("demo-app", 3), "resolved");
    let third = super::dev::dev_tick_once(&wb, "p1").expect("third tick");
    assert_eq!(third["done"], json!(true), "{third}");
    assert_eq!(third["active"], json!(0), "{third}");
    let session_new_titles: Vec<String> = agent
        .calls()
        .into_iter()
        .filter(|(capability, _)| capability == "session_new")
        .filter_map(|(_, arguments)| arguments["title"].as_str().map(str::to_string))
        .collect();
    assert_eq!(session_new_titles.len(), 3, "{session_new_titles:?}");
    for expected in ["1 A 基础", "2 B 并行", "3 C 下游"] {
        assert!(
            session_new_titles.iter().any(|title| title == expected),
            "missing session title {expected}: {session_new_titles:?}"
        );
    }
}

fn enable_serial_development(wb: &mut Workbench) {
    let dir = temp_dir("wb-serial-config");
    let path = dir.join("config.json");
    fs::write(&path, r#"{"workbench":{"serial_development":true}}"#)
        .expect("write serial config");
    wb.set_config_path(Some(path));
}

#[test]
fn dev_tick_serial_development_reuses_one_session_and_worktree_until_all_done() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A 基础", "todo", &[], None),
            (2, "B 并行", "todo", &[], None),
            (3, "C 下游", "todo", &[], None),
        ],
    ));
    let mut wb =
        agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    enable_serial_development(&mut wb);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let first = super::dev::dev_tick_once(&wb, "p1").expect("first tick");
    assert_eq!(first["dispatched"], json!(["1"]), "{first}");
    assert_eq!(first["active"], json!(1), "{first}");
    assert_eq!(first["serial"], json!(true), "{first}");
    let first_sessions = first["sessions"].as_array().expect("sessions");
    assert_eq!(first_sessions.len(), 1, "{first}");
    let execution_1 = first_sessions[0]["execution_id"]
        .as_str()
        .expect("execution 1")
        .to_string();
    let session_id = first_sessions[0]["session_id"]
        .as_str()
        .expect("session")
        .to_string();
    let worktree_path = {
        let opened = super::agent::load_execution(&paths, &execution_1).expect("execution 1");
        opened["worktree_path"]
            .as_str()
            .expect("worktree path")
            .to_string()
    };
    assert!(worktree_path.ends_with("serial-session"), "{worktree_path}");
    assert!(Path::new(&worktree_path).is_dir());
    let first_chat = agent
        .calls()
        .into_iter()
        .filter(|(name, _)| name == "chat")
        .map(|(_, arguments)| arguments)
        .next()
        .expect("first chat");
    let prompt = first_chat["prompt"].as_str().expect("prompt");
    assert!(
        prompt.contains("共享 git worktree 工作区（同一需求的串行会话共用）"),
        "{prompt}"
    );
    assert!(prompt.contains("同一会话会按顺序处理该需求的全部票据"), "{prompt}");
    assert!(prompt.contains("全部票据完成后再统一清理"), "{prompt}");
    assert!(prompt.contains("同一会话内自动调度"), "{prompt}");
    assert!(!prompt.contains("当前票据的独立 git worktree"), "{prompt}");
    assert!(!prompt.contains("{{"), "{prompt}");
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "session_new")
            .count(),
        1
    );

    let finished_1 = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_1,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(finished_1["status"], json!("done"), "{finished_1}");
    assert_eq!(finished_1["worktree_cleanup"]["removed"], json!(false));
    assert_eq!(
        finished_1["worktree_cleanup"]["reason"],
        json!("serial_session_waiting")
    );
    assert_eq!(finished_1["execution"]["worktree_removed"], json!(false));
    assert!(
        Path::new(&worktree_path).is_dir(),
        "共享 worktree 在还有票时必须保留"
    );

    // Agent 打完 finish 工具后回合还需要收尾；此时不能派下一张票。
    let busy = super::dev::dev_tick_once(&wb, "p1").expect("busy tick");
    assert_eq!(busy["dispatched"], json!([]), "{busy}");
    assert_eq!(busy["serial_session_busy"], json!(true), "{busy}");
    assert_eq!(busy["stalled"], json!(false), "{busy}");

    agent.set_running(&session_id, false);
    let second = super::dev::dev_tick_once(&wb, "p1").expect("second tick");
    assert_eq!(second["dispatched"], json!(["2"]), "{second}");
    assert_eq!(second["active"], json!(1), "{second}");
    let second_execution = second["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["ticket_id"] == json!("2"))
        .expect("ticket 2 session");
    let execution_2 = second_execution["execution_id"]
        .as_str()
        .expect("execution 2")
        .to_string();
    assert_ne!(execution_2, execution_1);
    assert_eq!(second_execution["session_id"], json!(session_id));
    let opened_2 = super::agent::load_execution(&paths, &execution_2).expect("execution 2");
    assert_eq!(opened_2["worktree_path"], json!(worktree_path));
    assert_eq!(opened_2["serial_session"], json!(true));
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "chat")
            .count(),
        2
    );
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "retry_turn")
            .count(),
        0
    );
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "session_new")
            .count(),
        1,
        "第二张票必须复用同一会话"
    );
    let second_chat = agent
        .calls()
        .into_iter()
        .filter(|(name, _)| name == "chat")
        .map(|(_, arguments)| arguments)
        .last()
        .expect("second chat");
    assert_eq!(second_chat["session_id"], json!(session_id));
    let second_prompt = second_chat["prompt"].as_str().expect("second prompt");
    assert!(second_prompt.contains("当前票据：2 B 并行"), "{second_prompt}");
    assert!(second_prompt.contains("共享 git worktree 工作区"), "{second_prompt}");
    assert!(!second_prompt.contains("{{"), "{second_prompt}");

    let finished_2 = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "2",
            "execution_id": execution_2,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(finished_2["worktree_cleanup"]["removed"], json!(false));
    assert_eq!(
        finished_2["worktree_cleanup"]["reason"],
        json!("serial_session_waiting")
    );
    assert!(Path::new(&worktree_path).is_dir());

    agent.set_running(&session_id, false);
    let third = super::dev::dev_tick_once(&wb, "p1").expect("third tick");
    assert_eq!(third["dispatched"], json!(["3"]), "{third}");
    let third_execution = third["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["ticket_id"] == json!("3"))
        .expect("ticket 3 session");
    let execution_3 = third_execution["execution_id"]
        .as_str()
        .expect("execution 3")
        .to_string();
    assert_eq!(third_execution["session_id"], json!(session_id));
    let opened_3 = super::agent::load_execution(&paths, &execution_3).expect("execution 3");
    assert_eq!(opened_3["worktree_path"], json!(worktree_path));

    fs::write(Path::new(&worktree_path).join("serial-3.txt"), "three\n").expect("ticket 3 file");
    let finished_3 = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_finish",
        json!({
            "project_id": "p1",
            "ticket_id": "3",
            "execution_id": execution_3,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(finished_3["worktree_cleanup"]["removed"], json!(true), "{finished_3}");
    assert_eq!(
        finished_3["worktree_cleanup"]["branch_removed"],
        json!(true),
        "{finished_3}"
    );
    assert_eq!(finished_3["execution"]["worktree_removed"], json!(true));
    assert!(
        !Path::new(&worktree_path).exists(),
        "最后一张票完成后共享 worktree 必须清理"
    );
    assert!(
        workspace.join("serial-3.txt").is_file(),
        "最后一张票的共享 worktree 改动应合入主工作区"
    );

    let records: Vec<Value> = super::agent::list_executions(&paths)
        .into_iter()
        .filter(|record| record["project_id"] == json!("p1"))
        .collect();
    assert_eq!(records.len(), 3, "{records:?}");
    for record in &records {
        assert_eq!(record["serial_session"], json!(true), "{record}");
        assert_eq!(record["session_id"], json!(session_id), "{record}");
        assert_eq!(record["worktree_path"], json!(worktree_path), "{record}");
        assert_eq!(record["worktree_removed"], json!(true), "{record}");
    }
    let final_tick = super::dev::dev_tick_once(&wb, "p1").expect("final tick");
    assert_eq!(final_tick["done"], json!(true), "{final_tick}");
    assert_eq!(final_tick["active"], json!(0), "{final_tick}");
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "chat")
            .count(),
        3
    );
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "session_new")
            .count(),
        1
    );
}

#[test]
fn dev_tick_serial_development_stops_after_current_ticket_failure() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A 基础", "todo", &[], None),
            (2, "B 后续", "todo", &[], None),
            (3, "C 更后", "todo", &[], None),
        ],
    ));
    let mut wb =
        agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    enable_serial_development(&mut wb);
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = super::dev::dev_tick_once(&wb, "p1").expect("first tick");
    assert_eq!(first["dispatched"], json!(["1"]), "{first}");
    let execution = first["sessions"][0]["execution_id"]
        .as_str()
        .expect("execution")
        .to_string();
    let session_id = first["sessions"][0]["session_id"]
        .as_str()
        .expect("session")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_dev_ticket_fail",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution,
            "reason": "环境缺少依赖"
        }),
    );
    agent.set_running(&session_id, false);
    let after_failure = super::dev::dev_tick_once(&wb, "p1").expect("failure tick");
    assert_eq!(after_failure["dispatched"], json!([]), "{after_failure}");
    assert_eq!(after_failure["active"], json!(0), "{after_failure}");
    assert_eq!(after_failure["stalled"], json!(true), "{after_failure}");
    let listed = call_ok(&wb, &host, "wb_tickets_list", json!({"project_id": "p1"}));
    let status = |id: &str| {
        listed["tickets"]
            .as_array()
            .expect("tickets")
            .iter()
            .find(|ticket| ticket["id"] == json!(id))
            .and_then(|ticket| ticket["status"].as_str())
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(status("1"), "blocked");
    assert_eq!(status("2"), "todo");
    assert_eq!(status("3"), "todo");
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "chat")
            .count(),
        1,
        "当前票失败后不能越过它派发后续票"
    );
}

#[test]
fn session_lookup_uses_latest_execution_when_serial_lane_shares_a_session() {
    let paths = paths();
    for (id, ticket, created) in [
        ("exec-shared-old", "1", 10_u64),
        ("exec-shared-new", "2", 20_u64),
    ] {
        super::agent::save_execution(
            &paths,
            id,
            &json!({
                "id": id,
                "session_id": "session-shared",
                "project_id": "p1",
                "ticket_id": ticket,
                "stage": "development",
                "status": "completed",
                "created_at_ms": created
            }),
        )
        .expect("save shared execution");
    }
    let listed = super::agent::list_by_session(&paths, "session-shared");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], json!("exec-shared-old"));
    assert_eq!(listed[1]["id"], json!("exec-shared-new"));
    let latest = super::agent::find_by_session(&paths, "session-shared")
        .expect("find")
        .expect("shared record");
    assert_eq!(latest["id"], json!("exec-shared-new"));
}

#[test]
fn dev_run_waits_for_pending_failure_decision_instead_of_failing_flow() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "development",
            "ticket_id": "1",
            "run_id": "run-wait",
            "requirement_id": "req-wait",
            "effort": "demo-app",
            "idempotency_key": "dev:1:wait"
        }),
    );
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_interrupted(&session_id, true);
    super::stop::handle_turn_interrupted(
        &wb,
        &json!({"session_id": session_id, "turn_id": "turn-1"}),
    )
    .expect("interrupted");
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision_id = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.failure"))
        .and_then(|row| row["id"].as_str())
        .expect("failure decision id")
        .to_string();
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_run",
        json!({
            "project_id": "p1",
            "requirement_id": "req-wait",
            "effort": "demo-app",
            "run_id": "run-wait",
            "interval_ms": 50,
            "max_rounds": 100
        }),
    );
    let task_id = started["task_id"].as_str().expect("task id").to_string();
    std::thread::sleep(Duration::from_millis(250));
    let running = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
    assert_eq!(
        running["task"]["state"],
        json!("running"),
        "pending failure decision must keep dev_run waiting: {running}"
    );
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "cancel", "source": "human"}),
    );
    assert_eq!(resolved["decision"]["status"], json!("resolved"), "{resolved}");
    let after_resolve = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    assert!(
        !after_resolve["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["status"] == json!("pending")),
        "{after_resolve}"
    );
    let mut task = Value::Null;
    for _ in 0..200 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        if task["task"]["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["task"]["state"], json!("completed"), "{task}");
    assert_eq!(task["task"]["result"]["stalled"], json!(true), "{task}");
}

#[test]
fn recover_dev_runs_restarts_only_paused_dev_wait_runs_without_duplicates() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let input = json!({
        "project_id": "p1",
        "requirement_id": "req-r",
        "effort": "demo-app"
    });
    for (run_id, pause_node) in [("run-dev", "dev_wait"), ("run-gate", "gate1")] {
        host.runs.lock().unwrap().push(json!({
            "run_id": run_id,
            "status": "paused",
        }));
        host.run_views.lock().unwrap().insert(
            run_id.to_string(),
            json!({
                "run_id": run_id,
                "status": "paused",
                "pause_reason": "wait",
                "pause_node": pause_node,
                "input": input,
            }),
        );
    }
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-done",
        "status": "cancelled",
    }));
    host.run_views.lock().unwrap().insert(
        "run-done".to_string(),
        json!({
            "run_id": "run-done",
            "status": "cancelled",
            "input": input,
        }),
    );

    let recovered = super::dev::recover_dev_runs(&wb, &host).expect("recover");
    assert_eq!(
        recovered["recovered"].as_array().map(Vec::len),
        Some(1),
        "{recovered}"
    );
    assert_eq!(recovered["recovered"][0]["run_id"], json!("run-dev"));
    let task_id = recovered["recovered"][0]["task_id"]
        .as_str()
        .expect("task id")
        .to_string();
    let running_dev_runs = || {
        call_ok(&wb, &host, "wb_tasks_list", json!({}))["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|task| task["kind"] == json!("workbench.dev-run") && task["state"] == json!("running"))
            .count()
    };
    assert_eq!(running_dev_runs(), 1);
    let again = super::dev::recover_dev_runs(&wb, &host).expect("again");
    assert_eq!(again["recovered"].as_array().map(Vec::len), Some(0), "{again}");
    assert_eq!(running_dev_runs(), 1, "恢复不能重复创建 dev-run 任务");
    let _ = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
}

#[test]
fn resolved_failure_retry_requeues_ticket_without_new_run_when_active() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "development",
            "ticket_id": "1",
            "run_id": "run-active",
            "requirement_id": "req-shared",
            "effort": "demo-app",
            "idempotency_key": "dev:1:shared"
        }),
    );
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.set_interrupted(&session_id, true);
    super::stop::handle_turn_interrupted(
        &wb,
        &json!({"session_id": session_id, "turn_id": "turn-1"}),
    )
    .expect("interrupted");
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision_id = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.failure"))
        .and_then(|row| row["id"].as_str())
        .expect("failure decision id")
        .to_string();
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-active",
        "status": "paused",
        "started_at": "2026-01-01T00:00:00Z"
    }));
    host.run_views.lock().unwrap().insert(
        "run-active".to_string(),
        json!({
            "run_id": "run-active",
            "status": "paused",
            "pause_reason": "wait",
            "pause_node": "dev_wait",
            "started_at": "2026-01-01T00:00:00Z",
            "input": {
                "project_id": "p1",
                "requirement_id": "req-shared",
                "effort": "demo-app"
            }
        }),
    );
    let before = wb.wake_generation();
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({"project_id": "p1", "id": decision_id, "answer": "retry", "source": "human"}),
    );
    assert_eq!(resolved["failure_action"]["requeued"], json!(true));
    assert_eq!(resolved["failure_action"]["started"], json!(false));
    assert_eq!(resolved["failure_action"]["reason"], json!("active_run"));
    assert_eq!(resolved["failure_action"]["run_id"], json!("run-active"));
    let task_id = resolved["failure_action"]["dev_run"]["task_id"]
        .as_str()
        .expect("dev_run task recovered on decision resolve")
        .to_string();
    assert_eq!(
        resolved["failure_action"]["dev_run"]["run_id"],
        json!("run-active")
    );
    assert_eq!(tracker.ticket_status("demo-app", 1), "open");
    assert!(host.starts.lock().unwrap().is_empty(), "不应另起 run");
    assert!(wb.wake_generation() > before, "重新排队后必须唤醒等待方");
    let log = std::process::Command::new("git")
        .args(["-C", workspace.to_str().unwrap(), "log", "-1", "--pretty=%s"])
        .output()
        .expect("git log");
    assert_eq!(
        String::from_utf8_lossy(&log.stdout).trim(),
        "chore: requeue ticket 1"
    );
    let _ = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
}

#[test]
fn dev_ticket_finish_commits_worktree_merges_main_and_cleans_up() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础能力", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    let execution_id = started["execution"]["id"].as_str().expect("exec").to_string();
    let worktree_path = started["execution"]["worktree_path"]
        .as_str()
        .expect("worktree path")
        .to_string();
    let prompt = started["prompt"].as_str().expect("prompt");
    assert!(prompt.contains(&worktree_path), "{prompt}");
    assert!(worktree_path.contains(".worktrees"), "{worktree_path}");
    assert_ne!(worktree_path, workspace.to_string_lossy());
    assert!(std::path::Path::new(&worktree_path).is_dir());
    fs::write(std::path::Path::new(&worktree_path).join("ticket.txt"), "ticket 1\n")
        .expect("ticket file");
    let finished = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_finish",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"},
            "commit_message": "feat: ticket 1"
        }),
    );
    assert_eq!(finished["status"], json!("done"));
    assert!(finished["worktree_commit"]
        .as_str()
        .is_some_and(|value| !value.is_empty()));
    assert_eq!(finished["integration"]["merged"], json!(true));
    assert_eq!(finished["worktree_cleanup"]["removed"], json!(true));
    assert_eq!(finished["execution"]["worktree_removed"], json!(true));
    assert!(!std::path::Path::new(&worktree_path).exists());
    assert_eq!(
        fs::read_to_string(workspace.join("ticket.txt")).expect("merged ticket").trim(),
        "ticket 1"
    );
    assert_eq!(tracker.ticket_status("demo-app", 1), "resolved");
}

#[test]
fn dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    let execution_id = first["execution"]["id"].as_str().expect("execution").to_string();
    let session_id = first["execution"]["session_id"]
        .as_str()
        .expect("session")
        .to_string();
    let calls = agent.calls();
    assert_eq!(
        calls.iter().filter(|(name, _)| name == "chat").count(),
        1,
        "首次实施走 chat: {calls:?}"
    );
    assert!(
        calls
            .iter()
            .all(|(name, _)| name != "retry_turn"),
        "首次实施不应走 retry_turn: {calls:?}"
    );

    let mark_failed = || {
        agent.set_running(&session_id, false);
        let mut record = super::agent::load_execution(&paths, &execution_id).expect("execution");
        record["status"] = json!("failed");
        record["dispatched"] = json!(true);
        record["session_running"] = json!(false);
        super::agent::save_execution(&paths, &execution_id, &record).expect("save failed execution");
    };
    let reset_ticket = || {
        tracker.set_snapshot(deck_snapshot(
            "demo-app",
            Some("# spec"),
            &[(1, "A 基础", "todo", &[], None)],
        ));
    };
    mark_failed();
    reset_ticket();
    let hint = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert_eq!(
        hint["agent_call_hint"]["capability"],
        json!("retry_turn"),
        "已有派发历史时 hint 应指向 retry_turn: {hint}"
    );
    assert_eq!(
        hint["agent_call_hint"]["arguments"]["session_id"],
        json!(session_id)
    );

    mark_failed();
    reset_ticket();
    let retried = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
    );
    assert_eq!(retried["dispatched"], json!(true));
    let calls = agent.calls();
    assert_eq!(
        calls.iter().filter(|(name, _)| name == "chat").count(),
        1,
        "重试不应再次 chat: {calls:?}"
    );
    let retry_calls: Vec<_> = calls
        .iter()
        .filter(|(name, _)| name == "retry_turn")
        .collect();
    assert!(
        retry_calls.iter().any(|(_, arguments)| {
            arguments["session_id"] == json!(session_id)
                && arguments["max_model_steps"] == json!(64)
        }),
        "重试应调用 retry_turn 并带 session/max steps: {calls:?}"
    );

    mark_failed();
    reset_ticket();
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_run",
        json!({
            "project_id": "p1",
            "effort": "demo-app",
            "run_id": "run-retry",
            "interval_ms": 50,
            "max_rounds": 20,
        }),
    );
    let task_id = started["task_id"].as_str().expect("task id").to_string();
    let mut dispatched_retry = false;
    for _ in 0..300 {
        if agent
            .calls()
            .iter()
            .filter(|(name, _)| name == "retry_turn")
            .count()
            >= 2
        {
            dispatched_retry = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(dispatched_retry, "dev_run 重试也应走 retry_turn: {:?}", agent.calls());
    assert_eq!(
        agent.calls().iter().filter(|(name, _)| name == "chat").count(),
        1,
        "dev_run 重试不应再次 chat"
    );
    let _ = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
}

#[test]
fn resolved_failure_ai_starts_new_chat_turn_with_failure_context() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "requirement_id": "req-shared"
        }),
    );
    let execution_id = first["execution"]["id"]
        .as_str()
        .expect("execution")
        .to_string();
    let session_id = first["execution"]["session_id"]
        .as_str()
        .expect("session")
        .to_string();
    agent.set_running(&session_id, false);
    let failed = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_fail",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "requirement_id": "req-shared",
            "reason": "发布检查失败：项目没有可导出的页面",
            "execution_id": execution_id
        }),
    );
    assert_eq!(failed["status"], json!("blocked"), "{failed}");
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({"project_id": "p1"}));
    let decision_id = listed["decisions"]
        .as_array()
        .expect("decisions")
        .iter()
        .find(|row| {
            row["source"] == json!("agent.failure")
                && row["links"]["ticket_id"] == json!("1")
        })
        .and_then(|row| row["id"].as_str())
        .expect("failure decision id")
        .to_string();
    host.runs.lock().unwrap().push(json!({
        "run_id": "run-ai-recovery",
        "status": "paused",
        "started_at": "2026-01-01T00:00:00Z"
    }));
    host.run_views.lock().unwrap().insert(
        "run-ai-recovery".to_string(),
        json!({
            "run_id": "run-ai-recovery",
            "status": "paused",
            "pause_reason": "wait",
            "pause_node": "dev_wait",
            "started_at": "2026-01-01T00:00:00Z",
            "input": {
                "project_id": "p1",
                "requirement_id": "req-shared",
                "effort": "demo-app"
            }
        }),
    );
    let resolved = call_ok(
        &wb,
        &host,
        "wb_decisions_resolve",
        json!({
            "project_id": "p1",
            "id": decision_id,
            "answer": "ai",
            "source": "human"
        }),
    );
    assert_eq!(resolved["failure_action"]["requeued"], json!(true), "{resolved}");
    assert_eq!(resolved["failure_action"]["recovery_set"], json!(true), "{resolved}");
    let task_id = resolved["failure_action"]["dev_run"]["task_id"]
        .as_str()
        .expect("dev-run task recovered")
        .to_string();
    let mut recovery_prompt = None;
    for _ in 0..300 {
        let calls = agent.calls();
        if let Some((_, arguments)) = calls.iter().filter(|(name, _)| name == "chat").nth(1) {
            recovery_prompt = arguments
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::to_string);
            if recovery_prompt.is_some() {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let recovery_prompt = recovery_prompt.expect("AI recovery must dispatch a new chat");
    assert!(
        recovery_prompt.contains("失败恢复：AI 分析/修复后重试"),
        "{recovery_prompt}"
    );
    assert!(
        recovery_prompt.contains("票据：1 A 基础"),
        "{recovery_prompt}"
    );
    assert!(
        recovery_prompt.contains("需求：req-shared"),
        "{recovery_prompt}"
    );
    assert!(
        recovery_prompt.contains("发布检查失败：项目没有可导出的页面"),
        "{recovery_prompt}"
    );
    let calls = agent.calls();
    assert_eq!(
        calls.iter().filter(|(name, _)| name == "chat").count(),
        2,
        "首次派发 + AI 恢复各一次 chat: {calls:?}"
    );
    assert!(
        calls.iter().all(|(name, _)| name != "retry_turn"),
        "AI 恢复必须走新 chat，不能复用 retry_turn: {calls:?}"
    );
    let mut record = super::agent::load_execution(&paths, &execution_id).expect("execution");
    for _ in 0..300 {
        if record["status"] == json!("running")
            && record["last_dispatch_mode"] == json!("chat_recovery")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        record = super::agent::load_execution(&paths, &execution_id).expect("execution");
    }
    assert_eq!(record["status"], json!("running"));
    assert_eq!(record["last_dispatch_mode"], json!("chat_recovery"));
    assert!(
        record.get("recovery_prompt").is_none(),
        "recovery_prompt 成功后必须清除: {record}"
    );
    let _ = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
}

#[test]
fn retry_turn_without_retryable_input_falls_back_to_ticket_chat() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let first = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "requirement_id": "req-shared"
        }),
    );
    let execution_id = first["execution"]["id"]
        .as_str()
        .expect("execution")
        .to_string();
    let session_id = first["execution"]["session_id"]
        .as_str()
        .expect("session")
        .to_string();
    agent.set_running(&session_id, false);
    let mut record =
        super::agent::load_execution(&paths, &execution_id).expect("execution record");
    record["status"] = json!("failed");
    record["dispatched"] = json!(true);
    record["session_running"] = json!(false);
    super::agent::save_execution(&paths, &execution_id, &record).expect("save failed execution");
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    agent.fail_retry_without_input();
    let retried = call_ok(
        &wb,
        &host,
        "wb_work_item_implement",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "effort": "demo-app",
            "requirement_id": "req-shared"
        }),
    );
    assert_eq!(retried["dispatched"], json!(true), "{retried}");
    let calls = agent.calls();
    assert_eq!(
        calls.iter().filter(|(name, _)| name == "retry_turn").count(),
        1,
        "先走 retry_turn: {calls:?}"
    );
    let chats: Vec<_> = calls
        .iter()
        .filter(|(name, _)| name == "chat")
        .map(|(_, args)| args)
        .collect();
    assert_eq!(chats.len(), 2, "首次 + 回退各一次 chat: {calls:?}");
    let fallback_prompt = chats[1]["prompt"].as_str().unwrap_or("");
    assert!(
        fallback_prompt.contains("/implement")
            && fallback_prompt.contains("票据：1")
            && fallback_prompt.contains("A 基础"),
        "回退 chat 应发送当前票据渲染 prompt: {fallback_prompt}"
    );
    let record = super::agent::load_execution(&paths, &execution_id).expect("execution");
    assert_eq!(record["last_dispatch_mode"], json!("chat_retry_fallback"));
    assert_eq!(record["last_dispatch_error"], Value::Null);
}

#[test]
fn workbench_max_model_steps_config_controls_dispatch_and_retry() {
    for (configured, expected) in [("10", Some(10_u64)), ("0", None)] {
        let paths = paths();
        let agent = Arc::new(FakeAgent::default());
        let tracker = FakeTracker::seeded(deck_snapshot(
            "demo-app",
            Some("# spec"),
            &[(1, "A 基础", "todo", &[], None)],
        ));
        let mut wb =
            agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
        let config_dir = temp_dir("wb-config");
        let config_path = config_dir.join("config.json");
        fs::write(
            &config_path,
            format!(r#"{{"workbench":{{"max_model_steps":{configured}}}}}"#),
        )
        .expect("write config");
        wb.set_config_path(Some(config_path));
        let host = FakeHost::default();
        let (_created, _workspace) = create_project(&wb, &host, "complex");
        let first = call_ok(
            &wb,
            &host,
            "wb_work_item_implement",
            json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
        );
        let execution_id = first["execution"]["id"].as_str().expect("execution").to_string();
        let session_id = first["execution"]["session_id"]
            .as_str()
            .expect("session")
            .to_string();
        let chat_arguments = agent
            .calls()
            .into_iter()
            .find(|(name, _)| name == "chat")
            .expect("chat call")
            .1;
        match expected {
            Some(limit) => assert_eq!(chat_arguments["max_model_steps"], json!(limit)),
            None => assert!(
                chat_arguments.get("max_model_steps").is_none(),
                "0 应表示不限: {chat_arguments}"
            ),
        }
        let _ = execution_id;

        let fail_and_requeue = || {
            agent.set_running(&session_id, false);
            let mut record = super::agent::load_execution(&paths, &first["execution"]["id"].as_str().expect("id")).expect("execution");
            record["status"] = json!("failed");
            record["dispatched"] = json!(true);
            record["session_running"] = json!(false);
            super::agent::save_execution(&paths, record["id"].as_str().expect("id"), &record)
                .expect("save failed execution");
            tracker.set_snapshot(deck_snapshot(
                "demo-app",
                Some("# spec"),
                &[(1, "A 基础", "todo", &[], None)],
            ));
        };
        fail_and_requeue();
        let hint = call_ok(
            &wb,
            &host,
            "wb_dev_ticket_start",
            json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
        );
        assert_eq!(hint["agent_call_hint"]["capability"], json!("retry_turn"));
        match expected {
            Some(limit) => assert_eq!(
                hint["agent_call_hint"]["arguments"]["max_model_steps"],
                json!(limit)
            ),
            None => assert!(
                hint["agent_call_hint"]["arguments"].get("max_model_steps").is_none(),
                "0 时 hint 不应带 max_model_steps: {hint}"
            ),
        }
        fail_and_requeue();
        call_ok(
            &wb,
            &host,
            "wb_work_item_implement",
            json!({"project_id": "p1", "ticket_id": "1", "effort": "demo-app"}),
        );
        let retry_arguments = agent
            .calls()
            .into_iter()
            .find(|(name, _)| name == "retry_turn")
            .expect("retry call")
            .1;
        match expected {
            Some(limit) => assert_eq!(retry_arguments["max_model_steps"], json!(limit)),
            None => assert!(
                retry_arguments.get("max_model_steps").is_none(),
                "0 时 retry 不应带 max_model_steps: {retry_arguments}"
            ),
        }
        assert_eq!(
            agent.calls().iter().filter(|(name, _)| name == "chat").count(),
            1
        );
    }
}

#[test]
fn flow_sync_applies_and_removes_configured_model_step_limit() {
    let mut flow: Value = serde_json::from_str(include_str!(
        "../../package/workbench-flows/workbench.pipeline.json"
    ))
    .expect("pipeline fixture json");
    super::flows::apply_model_step_limit(&mut flow, Some(10));
    let chat_nodes: Vec<Value> = flow["graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter(|node| {
            node["uses"]
                .as_str()
                .is_some_and(|uses| uses.starts_with("agent.chat@"))
        })
        .cloned()
        .collect();
    assert!(!chat_nodes.is_empty());
    for node in &chat_nodes {
        assert_eq!(node["in"]["max_model_steps"], json!(10), "{node}");
    }
    super::flows::apply_model_step_limit(&mut flow, None);
    for node in flow["graph"]["nodes"].as_array().expect("nodes") {
        if node["uses"]
            .as_str()
            .is_some_and(|uses| uses.starts_with("agent.chat@"))
        {
            assert!(node["in"].get("max_model_steps").is_none(), "{node}");
        }
    }
}

#[test]
fn dev_tick_done_ignores_stale_pending_on_completed_tickets() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    let execution_id = started["execution"]["id"].as_str().expect("execution").to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .expect("session")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": execution_id,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );
    assert_eq!(tracker.ticket_status("demo-app", 1), "resolved");
    // 模拟旧会话结束后遗留的“下一步”pending interaction；票据已关，不应再阻塞 dev_run。
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "next-ticket",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "接下来做哪张？",
            "multiple": false,
            "options": [{"id": "stop", "label": "先停在这里"}]
        }),
    );
    let tick = super::dev::dev_tick_once(&wb, "p1").expect("tick");
    assert_eq!(tick["done"], json!(true), "{tick}");
    assert_eq!(tick["active"], json!(0), "{tick}");
    let execution = super::agent::list_executions(&paths)
        .into_iter()
        .find(|record| record["ticket_id"] == json!("1"))
        .expect("execution record");
    assert_eq!(execution["status"], json!("completed"));
    assert_eq!(execution["session_pending"], json!(false));
}

#[test]
fn flow_run_stop_cancels_dev_run_task() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础", "todo", &[], None)],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_run",
        json!({
            "project_id": "p1",
            "run_id": "run-stop-dev",
            "interval_ms": 60_000,
            "max_rounds": 50,
        }),
    );
    let task_id = started["task_id"].as_str().expect("task id").to_string();
    let mut dispatched = false;
    for _ in 0..1000 {
        if super::agent::list_executions(&paths)
            .into_iter()
            .any(|record| {
                record["ticket_id"] == json!("1") && record["dispatched"] == json!(true)
            })
        {
            dispatched = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(dispatched, "dev_run did not dispatch ticket 1");
    let run = json!({
        "run_id": "run-stop-dev",
        "flow": "webxui.workbench.pipeline",
        "status": "cancelled",
        "input": {"project_id": "p1"}
    });
    let stopped = super::stop::apply_flow_stop(
        &wb,
        "run-stop-dev",
        &run,
        &json!({"status": "cancelled", "reason": "用户取消"}),
    )
    .expect("stop");
    assert_eq!(stopped["stopped_executions"], json!(1), "{stopped}");
    assert_eq!(stopped["cancelled_dev_runs"], json!(1), "{stopped}");
    let mut task = Value::Null;
    for _ in 0..1000 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("cancelled") || task["state"] == json!("completed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("cancelled"), "{task}");
}

#[test]
fn dev_run_wakes_on_ticket_completion_before_fallback_interval() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[
            (1, "A 基础", "todo", &[], None),
            (2, "B 下游", "todo", &[1], None),
        ],
    ));
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_run",
        json!({
            "project_id": "p1",
            "interval_ms": 60_000,
            "max_rounds": 50,
        }),
    );
    let task_id = started["task_id"].as_str().expect("task id").to_string();
    let mut first_execution = Value::Null;
    for _ in 0..300 {
        first_execution = super::agent::list_executions(&paths)
            .into_iter()
            .find(|record| {
                record["ticket_id"] == json!("1")
                    && record["dispatched"] == json!(true)
                    && record["status"] == json!("running")
            })
            .unwrap_or(Value::Null);
        if !first_execution.is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(first_execution["ticket_id"], json!("1"));
    let first_session = first_execution["session_id"]
        .as_str()
        .expect("first session")
        .to_string();
    let first_execution_id = first_execution["id"]
        .as_str()
        .expect("first execution")
        .to_string();
    agent.set_running(&first_session, false);
    call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "execution_id": first_execution_id,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );

    let mut second_execution = Value::Null;
    for _ in 0..300 {
        second_execution = super::agent::list_executions(&paths)
            .into_iter()
            .find(|record| {
                record["ticket_id"] == json!("2")
                    && record["dispatched"] == json!(true)
                    && record["status"] == json!("running")
            })
            .unwrap_or(Value::Null);
        if !second_execution.is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        second_execution["ticket_id"],
        json!("2"),
        "dev_run did not wake to dispatch the unlocked ticket"
    );
    let second_session = second_execution["session_id"]
        .as_str()
        .expect("second session")
        .to_string();
    let second_execution_id = second_execution["id"]
        .as_str()
        .expect("second execution")
        .to_string();
    agent.set_running(&second_session, false);
    call_ok(
        &wb,
        &host,
        "wb_dev_ticket_complete",
        json!({
            "project_id": "p1",
            "ticket_id": "2",
            "execution_id": second_execution_id,
            "verification": {"build_ok": true, "tests_ok": true, "summary": "ok"}
        }),
    );

    let mut task = Value::Null;
    for _ in 0..300 {
        let got = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        task = got["task"].clone();
        if task["state"] == json!("completed") || task["state"] == json!("failed") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if task["state"] != json!("completed") {
        let _ = call_ok(&wb, &host, "wb_tasks_cancel", json!({"id": task_id}));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    assert_eq!(task["result"]["done"], json!(true), "{task}");
}

#[test]
fn completion_start_launches_flow_only_when_requirement_is_checking() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, _workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "完成核对测试"}),
    );
    let req_id = created["requirement"]["id"].as_str().expect("req id").to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort = super::requirements::assign_effort(&paths, &project, &req_id)
        .expect("assign effort");
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("规格"),
        &[(1, "实施票", "done", &[], None)],
    ));
    let rows = call_ok(&wb, &host, "wb_requirements_list", json!({"project_id": "p1"}));
    let row = rows["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(req_id))
        .expect("requirement row");
    assert_eq!(row["status"], json!("completion_check"));
    let started = call_ok(
        &wb,
        &host,
        "wb_requirement_completion_start",
        json!({"project_id": "p1", "requirement_id": req_id}),
    );
    assert_eq!(started["started"], json!(true), "{started}");
    let starts = host.starts.lock().unwrap();
    let last = starts.last().expect("flow start");
    assert_eq!(last["flow"], json!("webxui.workbench.complete"));
    assert_eq!(last["input"]["requirement_id"], json!(req_id));
    assert_eq!(last["input"]["effort"], json!(effort));
}

#[test]
fn packaged_completion_flow_fixture_registers() {
    let value: Value = serde_json::from_str(include_str!(
        "../../package/workbench-flows/workbench.complete.json"
    ))
    .expect("completion flow fixture json");
    assert_eq!(value["id"], json!("webxui.workbench.complete"));
    let bindings = value["bindings"].as_object().expect("bindings");
    for key in [
        "webxui.wb_agent_execution_open@0",
        "agent.chat@0",
        "webxui.wb_prompt_render@0",
        "webxui.wb_agent_execution_watch@0",
        "webxui.wb_completion_check@0",
        "webxui.wb_requirements_implement@0",
    ] {
        assert!(bindings.contains_key(key), "missing binding {key}");
    }
    let host = FakeHost::default();
    let registered = flows::register(
        &host,
        &json!({"definitions": [{"id": value["id"], "definition": value}]}),
    )
    .expect("register completion flow");
    assert_eq!(registered["flows"][0]["action"], json!("upserted"));
}

#[test]
fn pending_release_tracks_git_commits_and_finishes_with_spk_attachments() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "dev", "content": "development complete"}),
    );
    fs::write(workspace.join("done.txt"), "completed work").expect("write");
    let status = std::process::Command::new("git")
        .args(["-C", workspace.to_str().unwrap(), "add", "-A"])
        .status()
        .expect("git add");
    assert!(status.success());
    let status = std::process::Command::new("git")
        .args([
            "-C",
            workspace.to_str().unwrap(),
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "feat: completed work",
        ])
        .status()
        .expect("git commit");
    assert!(status.success());
    let listed = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    assert_eq!(listed["total"], json!(0), "{listed}");
    let pending = &listed["releases"][0];
    assert_eq!(pending["status"], json!("pending"), "{listed}");
    let pending_id = pending["id"].as_str().expect("pending id").to_string();
    let head = pending["headCommit"].as_str().expect("head").to_string();
    assert!(!head.is_empty());
    assert!(!pending["commits"].as_array().expect("commits").is_empty());
    let began = super::begin_pending_publish(
        &wb,
        &json!({"project_id": "p1", "pending_id": pending_id}),
    )
    .expect("begin pending publish");
    assert_eq!(began["status"], json!("publishing"));

    let spk = workspace.join("releases").join("demo-0.1.0.spk");
    fs::create_dir_all(workspace.join("releases")).expect("releases dir");
    fs::write(&spk, b"spk-bytes").expect("spk");
    let release_path = workspace.join("releases").join("0.1.0.json");
    fs::write(
        &release_path,
        serde_json::to_vec(&json!({
            "version": "0.1.0",
            "publishedAtMs": 1,
            "gitHead": head,
            "result": {"packages": [{
                "file": "demo-0.1.0.spk",
                "path": spk.to_string_lossy(),
                "platform": "x86_64-pc-windows-msvc",
                "size": 9,
                "sha256": "abc"
            }]}
        }))
        .unwrap(),
    )
    .expect("release metadata");
    let finished = super::finish_pending_publish(
        &wb,
        &json!({"project_id": "p1", "pending_id": pending_id}),
        &json!({
            "releasePath": release_path.to_string_lossy(),
            "result": {"packages": [{
                "file": "demo-0.1.0.spk",
                "path": spk.to_string_lossy(),
                "platform": "x86_64-pc-windows-msvc",
                "size": 9,
                "sha256": "abc"
            }]}
        }),
    )
    .expect("finish pending publish");
    assert_eq!(finished["status"], json!("published"), "{finished}");
    assert_eq!(finished["id"], json!(pending_id));
    assert_eq!(finished["attachments"][0]["name"], json!("demo-0.1.0.spk"));
    assert!(!workspace.join("releases").join("pending.json").exists());
    let after = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    assert_eq!(after["total"], json!(1), "{after}");
    assert_eq!(after["pending"], Value::Null);
    assert_eq!(after["releases"][0]["status"], json!("published"));
    let (resolved, name) = super::release_attachment_file(
        &paths,
        &json!({"project_id": "p1", "release_id": "0.1.0", "path": spk.to_string_lossy()}),
    )
    .expect("attachment file");
    assert_eq!(resolved, spk);
    assert_eq!(name, "demo-0.1.0.spk");
    let denied = super::release_attachment_file(
        &paths,
        &json!({"project_id": "p1", "release_id": "0.1.0", "path": workspace.join("done.txt").to_string_lossy()}),
    );
    assert!(denied.is_err());
}

#[test]
fn skip_review_project_skips_code_review_in_dev_prompt() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    tracker.set_snapshot(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "A 基础能力", "todo", &[], None)],
    ));
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench_with_tracker(&paths, Arc::clone(&agent), Arc::clone(&tracker));
    let host = FakeHost::default();
    let workspace = temp_dir("workspace-skip-review");
    let created = call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": workspace.to_string_lossy(),
            "title": "Demo App",
            "kind": "complex",
            "skip_review": true,
        }),
    );
    assert_eq!(created["project"]["skip_review"], json!(true));
    let started = call_ok(
        &wb,
        &host,
        "wb_dev_ticket_start",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    let prompt = started["prompt"].as_str().expect("prompt");
    assert!(prompt.contains("跳过完成核对与 code review"), "{prompt}");
    assert!(!prompt.contains("完成后调用 Skill 工具加载 code-review"), "{prompt}");
    assert!(prompt.contains("tdd"), "{prompt}");
}

#[test]
fn progress_and_pending_count_tickets_across_requirement_efforts() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "多需求项目的实施票应进入项目进度"}),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort = super::requirements::assign_effort(&paths, &project, &requirement_id)
        .expect("assign effort");
    assert_ne!(effort, project.slug, "requirement effort must differ from project slug");
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[(1, "完成能力", "done", &[], None)],
    ));

    let progress = call_ok(
        &wb,
        &host,
        "wb_progress_get",
        json!({"project_id": "p1"}),
    );
    assert_eq!(progress["tickets"]["total"], json!(1), "{progress}");
    assert_eq!(progress["tickets"]["done"], json!(1), "{progress}");
    assert_eq!(progress["tickets"]["all_done"], json!(true), "{progress}");
    assert_eq!(progress["gates"]["G3"], json!(true), "{progress}");

    let listed = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    let pending = &listed["pending"];
    assert_eq!(pending["status"], json!("pending"), "{listed}");
    assert_eq!(pending["completedTicketCount"], json!(1), "{listed}");
    assert_eq!(pending["openTicketCount"], json!(0), "{listed}");
    let pending_id = pending["id"].as_str().expect("pending id").to_string();

    fs::write(workspace.join("next.txt"), "committed after pending").unwrap();
    super::store::commit(&workspace, "feat: next commit").expect("commit");
    let stale = super::begin_pending_publish(
        &wb,
        &json!({"project_id": "p1", "pending_id": pending_id}),
    )
    .expect_err("HEAD changed after pending snapshot must be rejected");
    assert!(stale.contains("HEAD 已变化"), "{stale}");

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn dev_run_completion_writes_pending_release_without_a_list_refresh() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let created = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({"project_id": "p1", "body": "开发完成应主动写待发布记录"}),
    );
    let requirement_id = created["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort = super::requirements::assign_effort(&paths, &project, &requirement_id)
        .expect("assign effort");
    tracker.set_snapshot(deck_snapshot(
        &effort,
        Some("# spec"),
        &[(1, "完成能力", "done", &[], None)],
    ));
    assert!(!workspace.join("releases").join("pending.json").exists());

    let started = call_ok(
        &wb,
        &host,
        "wb_dev_run",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_id,
            "effort": effort,
            "interval_ms": 50,
            "max_rounds": 10
        }),
    );
    let task_id = started["task_id"].as_str().expect("task id").to_string();
    let mut task = Value::Null;
    for _ in 0..300 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        if task["task"]["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(task["task"]["state"], json!("completed"), "{task}");
    assert_eq!(task["task"]["result"]["done"], json!(true), "{task}");

    let pending_path = workspace.join("releases").join("pending.json");
    let pending: Value = serde_json::from_slice(&fs::read(&pending_path).expect("pending written"))
        .expect("pending json");
    let head = call_ok(&wb, &host, "wb_progress_get", json!({"project_id": "p1"}));
    assert_eq!(head["gates"]["G3"], json!(true), "{head}");
    assert_eq!(pending["status"], json!("pending"), "{pending}");
    assert_eq!(pending["completedTicketCount"], json!(1), "{pending}");
    assert_eq!(pending["openTicketCount"], json!(0), "{pending}");
    let git_head = std::process::Command::new("git")
        .args(["-C", workspace.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .expect("git head");
    assert!(git_head.status.success());
    assert_eq!(
        pending["headCommit"],
        json!(String::from_utf8_lossy(&git_head.stdout).trim()),
        "{pending}"
    );

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn dev_run_completion_retries_leftover_worktree_cleanup() {
    let paths = paths();
    let tracker = Arc::new(FakeTracker::default());
    let wb = workbench_with_tracker(&paths, Arc::clone(&tracker));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let effort = "demo-req-0001";
    tracker.set_snapshot(deck_snapshot(
        effort,
        Some("# spec"),
        &[(1, "完成能力", "done", &[], None)],
    ));
    let ticket_branch = "ticket/demo-req-0001-99";
    let branch = std::process::Command::new("git")
        .args(["-C", workspace.to_str().unwrap(), "branch", ticket_branch])
        .status()
        .expect("git branch");
    assert!(branch.success());
    let orphan = workspace.join(".worktrees").join("demo-req-0001-99");
    fs::create_dir_all(orphan.join("webxui")).expect("orphan dir");
    fs::write(orphan.join("webxui").join("package.json"), "{}\n").expect("orphan file");
    super::agent::save_execution(
        &paths,
        "exec-orphan-cleanup",
        &json!({
            "id": "exec-orphan-cleanup",
            "session_id": "session-orphan-cleanup",
            "project_id": "p1",
            "requirement_id": "req-other",
            "effort": effort,
            "ticket_id": "99",
            "stage": "development",
            "status": "completed",
            "worktree_path": orphan.to_string_lossy(),
            "worktree_branch": ticket_branch,
            "worktree_removed": false,
            "created_at_ms": 1
        }),
    )
    .expect("save orphan execution");

    let started = call_ok(
        &wb,
        &host,
        "wb_dev_run",
        json!({
            "project_id": "p1",
            "effort": effort,
            "interval_ms": 50,
            "max_rounds": 10
        }),
    );
    let task_id = started["task_id"].as_str().expect("task id").to_string();
    let mut task = Value::Null;
    for _ in 0..300 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({"id": task_id}));
        if task["task"]["state"] != json!("running") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(task["task"]["state"], json!("completed"), "{task}");
    assert_eq!(task["task"]["result"]["done"], json!(true), "{task}");
    assert_eq!(
        task["task"]["result"]["worktree_cleanup"][0]["cleanup"]["removed"],
        json!(true),
        "{task}"
    );
    assert!(!orphan.exists(), "orphan worktree should be cleaned");
    let branch_check = std::process::Command::new("git")
        .args([
            "-C",
            workspace.to_str().unwrap(),
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{ticket_branch}"),
        ])
        .status()
        .expect("git show-ref");
    assert!(!branch_check.success(), "ticket branch should be deleted");
    let record = super::agent::list_executions(&paths)
        .into_iter()
        .find(|record| record["id"] == json!("exec-orphan-cleanup"))
        .expect("orphan execution record");
    assert_eq!(
        record["worktree_removed"],
        json!(true),
        "{record}"
    );
    assert_eq!(
        record["worktree_cleanup"]["branch_removed"],
        json!(true),
        "{record}"
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn pending_source_snapshot_reads_commit_not_dirty_worktree() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_artifact_put",
        json!({"project_id": "p1", "kind": "dev", "content": "development complete"}),
    );
    fs::write(workspace.join("source.txt"), "committed source").unwrap();
    super::store::commit(&workspace, "feat: committed source").expect("commit");
    let listed = call_ok(&wb, &host, "wb_releases_list", json!({"project_id": "p1"}));
    let pending = &listed["pending"];
    let pending_id = pending["id"].as_str().expect("pending id").to_string();
    let head = pending["headCommit"].as_str().expect("head").to_string();
    let project = store::project(&paths, "p1").expect("project");

    fs::write(workspace.join("source.txt"), "dirty working tree").unwrap();
    fs::write(workspace.join("untracked.txt"), "untracked").unwrap();
    let began = super::begin_pending_publish(
        &wb,
        &json!({"project_id": "p1", "pending_id": pending_id}),
    )
    .expect("dirty workspace must not block commit snapshot publish");
    assert_eq!(began["status"], json!("publishing"), "{began}");

    let base = temp_dir("pending-source");
    let target = base.join("worktree");
    let snapshot = super::release::materialize_pending_source(&project, &pending_id, &target)
        .expect("materialize pending source");
    assert_eq!(snapshot.commit(), head);
    assert_eq!(
        fs::read_to_string(snapshot.workspace().join("source.txt")).unwrap(),
        "committed source"
    );
    assert!(!snapshot.workspace().join("untracked.txt").exists());
    assert_ne!(snapshot.workspace(), workspace.as_path());
    let snapshot_path = snapshot.workspace().to_path_buf();
    drop(snapshot);
    assert!(!snapshot_path.exists(), "snapshot worktree should be removed");

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
    let _ = fs::remove_dir_all(&base);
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
            "version": 1,
            "gates": { "G1": false, "G2": false, "G4": false },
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
                "gates": { "G1": true, "G2": true, "G4": false },
                "questions": {
                    "stages": ["development", "requirement", "development"],
                    "mode": "recommended"
                },
                "tools": { "auto_approve": true }
            }
        }),
    );
    assert_eq!(
        saved["auto_approval"]["questions"]["stages"],
        json!(["development", "requirement"])
    );
    assert_eq!(
        saved["auto_approval"]["tools"]["auto_approve"],
        json!(true)
    );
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

    let invalid = call_err(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G3": true } }
        }),
    );
    assert!(invalid.contains("G3"), "{invalid}");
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
            "auto_approval": { "gates": { "G1": true } }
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
fn auto_gate_approval_resolves_only_enabled_flow_gates() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G1": true, "G4": false } }
        }),
    );

    let g1 = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认需求与规格（G1）",
            "options": [
                { "id": "approve", "label": "确认，进入原型" },
                { "id": "rework", "label": "退回修改需求" }
            ],
            "allow_free_text": true,
            "source": "flow.on_pause",
            "stage": "requirement",
            "gate": "G1",
            "run_id": "run-auto-g1",
            "wait_id": "gate1#1",
            "ai_recommendation": { "answer": "rework" }
        }),
    );
    assert_eq!(g1["decision"]["status"], json!("resolved"), "{g1}");
    assert_eq!(g1["decision"]["answer"]["value"], json!("approve"));
    assert_eq!(g1["decision"]["resolver"]["kind"], json!("rule"));
    assert_eq!(g1["decision"]["resolver"]["auto"], json!(true));
    assert_eq!(g1["flow_submit"]["action"], json!("submit"), "{g1}");
    assert_eq!(
        host.submits.lock().unwrap().last().unwrap()["values"]["answer"],
        json!("approve")
    );

    let g4_pending = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认发布（G4）",
            "options": [
                { "id": "publish", "label": "确认发布" },
                { "id": "cancel", "label": "暂不发布" }
            ],
            "source": "flow.on_pause",
            "stage": "release",
            "gate": "G4",
            "run_id": "run-manual-g4",
            "wait_id": "gate4#1"
        }),
    );
    assert_eq!(g4_pending["decision"]["status"], json!("pending"), "{g4_pending}");
    assert_eq!(g4_pending["decision"]["resolver"]["kind"], json!("human"));
    assert!(g4_pending.get("flow_submit").is_none());

    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G1": false, "G4": true } }
        }),
    );
    let g4 = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "确认发布（G4）",
            "options": [
                { "id": "publish", "label": "确认发布" },
                { "id": "cancel", "label": "暂不发布" }
            ],
            "source": "flow.on_pause",
            "stage": "release",
            "gate": "G4",
            "run_id": "run-auto-g4",
            "wait_id": "gate4#1"
        }),
    );
    assert_eq!(g4["decision"]["status"], json!("resolved"), "{g4}");
    assert_eq!(g4["decision"]["answer"]["value"], json!("publish"));
    assert_eq!(g4["flow_submit"]["action"], json!("submit"), "{g4}");
    assert_eq!(
        host.submits.lock().unwrap().last().unwrap()["values"]["answer"],
        json!("publish")
    );

    let manual = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "普通手工问题",
            "options": [{ "id": "publish", "label": "发布" }],
            "source": "manual",
            "gate": "G4",
            "run_id": "run-manual",
            "wait_id": "gate4#2"
        }),
    );
    assert_eq!(manual["decision"]["status"], json!("pending"), "{manual}");
    let incomplete = call_ok(
        &wb,
        &host,
        "wb_decisions_open",
        json!({
            "project_id": "p1",
            "question": "缺少 wait 的 G4",
            "options": [{ "id": "publish", "label": "发布" }],
            "source": "flow.on_pause",
            "gate": "G4",
            "run_id": "run-manual-missing-wait"
        }),
    );
    assert_eq!(incomplete["decision"]["status"], json!("pending"));
    assert_eq!(incomplete["decision"]["resolver"]["kind"], json!("human"));

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn question_recommendation_auto_resolves_all_questions_and_writes_back() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["development"], "mode": "recommended" }
            }
        }),
    );
    let opened = open_execution(&wb, &host, "question-auto-all");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }, { "id": "remote", "label": "远端" }],
            "recommendation": { "selected": ["local"] }
        }),
    );
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "features",
            "sourceMessageIndex": 1,
            "ordinal": 2,
            "title": "启用功能",
            "multiple": true,
            "options": [{ "id": "logs", "label": "日志" }, { "id": "metrics", "label": "指标" }],
            "recommendation": { "selected": ["logs", "metrics"] }
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({ "project_id": "p1", "execution_id": execution_id, "apply": true }),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({ "project_id": "p1" }));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .expect("question decision");
    assert_eq!(decision["status"], json!("resolved"), "{decision}");
    assert_eq!(decision["resolver"]["kind"], json!("ai"));
    assert_eq!(decision["resolver"]["auto"], json!(true));
    assert_eq!(decision["resolution"]["source"], json!("ai"));
    assert_eq!(
        decision["questions"][0]["recommendation"]["selected"],
        json!(["local"])
    );
    assert_eq!(
        decision["questions"][1]["recommendation"]["selected"],
        json!(["logs", "metrics"])
    );
    assert_eq!(decision["answer"]["answers"][0]["selected"], json!(["local"]));
    assert_eq!(
        decision["answer"]["answers"][1]["selected"],
        json!(["logs", "metrics"])
    );
    assert_eq!(checked["results"][0]["action"], json!("decision_resolved"));
    assert_eq!(
        agent
            .calls()
            .iter()
            .filter(|(capability, _)| capability == "chat")
            .count(),
        0,
        "auto resolve must not call a model"
    );

    let watch = call_ok(
        &wb,
        &host,
        "wb_agent_execution_watch",
        json!({
            "project_id": "p1",
            "execution_id": execution_id,
            "interval_ms": 20,
            "max_rounds": 100
        }),
    );
    let watch_task = watch["task_id"].as_str().expect("watch task id").to_string();
    let mut applied = false;
    for _ in 0..200 {
        let got = call_ok(
            &wb,
            &host,
            "wb_agent_execution_get",
            json!({ "project_id": "p1", "execution_id": execution_id }),
        );
        if (got["execution"]["interaction_audit"].as_array())
            .into_iter()
            .flatten()
            .any(|entry| entry["applied"] == json!(true))
        {
            applied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(applied, "watcher must auto-apply the resolved question without a manual apply call");
    let mut task = Value::Null;
    for _ in 0..200 {
        task = call_ok(&wb, &host, "wb_tasks_get", json!({ "id": watch_task }))["task"].clone();
        if matches!(task["state"].as_str(), Some("completed" | "failed" | "cancelled")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(task["state"], json!("completed"), "{task}");
    let chat = agent
        .calls()
        .into_iter()
        .rev()
        .find(|(capability, _)| capability == "chat")
        .expect("chat writeback");
    let responses = chat.1["interaction_responses"].as_array().expect("responses");
    assert_eq!(responses[0]["interactionId"], json!("deploy"));
    assert_eq!(responses[0]["selected"], json!(["local"]));
    assert_eq!(responses[1]["interactionId"], json!("features"));
    assert_eq!(responses[1]["selected"], json!(["logs", "metrics"]));

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn question_auto_approval_falls_back_when_any_recommendation_is_missing_or_invalid() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["development"], "mode": "recommended" }
            }
        }),
    );
    let opened = open_execution(&wb, &host, "question-auto-fallback");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    for (ordinal, interaction_id, recommendation) in [
        (1, "no-recommendation", Value::Null),
        (2, "unknown-option", json!({ "selected": ["ghost"] })),
        (3, "single-too-many", json!({ "selected": ["a", "b"] })),
    ] {
        let mut interaction = json!({
            "kind": "question",
            "interactionId": interaction_id,
            "sourceMessageIndex": 1,
            "ordinal": ordinal,
            "title": interaction_id,
            "multiple": false,
            "options": [{ "id": "a", "label": "A" }, { "id": "b", "label": "B" }]
        });
        if !recommendation.is_null() {
            interaction["recommendation"] = recommendation;
        }
        agent.push_interaction(&session_id, interaction);
    }
    call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({ "project_id": "p1", "execution_id": execution_id, "apply": true }),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({ "project_id": "p1" }));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .expect("question decision");
    assert_eq!(decision["status"], json!("pending"), "{decision}");
    assert_eq!(decision["resolver"]["kind"], json!("human"));
    assert_eq!(decision["resolver"]["auto"], json!(false));
    assert!(decision["answer"].is_null());
    let questions = decision["questions"].as_array().expect("questions");
    assert_eq!(questions.len(), 3, "malformed recommendations must not drop questions");
    assert!(questions.iter().all(|question| question["recommendation"].is_null()));

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn question_auto_approval_requires_current_stage_to_be_enabled() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": {
                "questions": { "stages": ["requirement"], "mode": "recommended" }
            }
        }),
    );
    let opened = open_execution(&wb, &host, "question-auto-stage");
    let execution_id = opened["execution"]["id"].as_str().expect("execution id").to_string();
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "deploy",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "怎么部署",
            "multiple": false,
            "options": [{ "id": "local", "label": "本地" }],
            "recommendation": { "selected": ["local"] }
        }),
    );
    call_ok(
        &wb,
        &host,
        "wb_agent_interaction_check",
        json!({ "project_id": "p1", "execution_id": execution_id, "apply": true }),
    );
    let listed = call_ok(&wb, &host, "wb_decisions_list", json!({ "project_id": "p1" }));
    let decision = listed["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == json!("agent.question"))
        .expect("question decision");
    assert_eq!(decision["status"], json!("pending"));
    assert_eq!(decision["resolver"]["kind"], json!("human"));
    assert_eq!(
        decision["questions"][0]["recommendation"]["selected"],
        json!(["local"]),
        "recommendation remains visible even when auto approval is disabled"
    );

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn g2_auto_confirmation_uses_existing_build_screenshot_confirm_path_without_signal() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({ "project_id": "p1", "body": "自动确认 G2" }),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    let project = store::project(&paths, "p1").expect("project");
    let effort = super::requirements::assign_effort(&paths, &project, &requirement_id)
        .expect("effort");
    for name in ["auto-home", "auto-detail"] {
        call_ok(
            &wb,
            &host,
            "wb_prototype_page_save",
            json!({
                "project_id": "p1",
                "requirement_id": requirement_id,
                "page": {
                    "name": name,
                    "title": name,
                    "source": format!("<main data-wx-id=\"root\">{name}</main>")
                }
            }),
        );
    }
    *host.preview_base.lock().unwrap() = Some("http://127.0.0.1:4321".to_string());
    *host.screenshot_bytes.lock().unwrap() = b"\x89PNG\r\n\x1a\nfake".to_vec();

    let auto = super::source_baseline::auto_confirm_requirement_with(
        &wb,
        &host,
        &paths,
        &project,
        &requirement_id,
        |_, _| Ok(json!({ "ok": true })),
    )
    .expect("auto confirm");
    assert_eq!(auto["confirmed"], json!(true), "{auto}");
    assert_eq!(auto["auto_confirmed_pages"], json!(2));
    assert!(auto["signal"].is_null());
    assert!(host.signals.lock().unwrap().is_empty());
    let urls = host.screenshot_urls.lock().unwrap().clone();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls.iter().any(|url| url.contains("/svelte/p1/#/auto-home")));
    assert!(urls.iter().any(|url| url.contains("/svelte/p1/#/auto-detail")));
    assert!(
        workspace
            .join(".workbench/prototype-confirmations")
            .join(format!("{requirement_id}.json"))
            .exists()
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({
            "project_id": "p1",
            "stage": "prototype",
            "requirement_id": requirement_id,
            "effort": effort
        }),
    );
    assert_eq!(checked["confirmed"], json!(true), "{checked}");

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn g2_auto_confirmation_waits_for_idle_agent_and_enabled_policy() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({ "project_id": "p1", "body": "等待 Agent 空闲" }),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_prototype_page_save",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_id,
            "page": {
                "name": "guard-home",
                "title": "guard-home",
                "source": "<main data-wx-id=\"root\">guard-home</main>"
            }
        }),
    );
    let check = || {
        call_ok(
            &wb,
            &host,
            "wb_stage_check",
            json!({
                "project_id": "p1",
                "stage": "prototype",
                "requirement_id": requirement_id
            }),
        )
    };
    let off = check();
    assert_eq!(off["confirmed"], json!(false));
    assert!(off["auto_confirm"].is_null());

    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G2": true } }
        }),
    );
    let missing = check();
    assert_eq!(
        missing["auto_confirm"]["reason"],
        json!("prototype_execution_not_found"),
        "{missing}"
    );

    let opened = call_ok(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "prototype",
            "requirement_id": requirement_id,
            "idempotency_key": "prototype-auto-guard"
        }),
    );
    let session_id = opened["execution"]["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let running = check();
    assert_eq!(
        running["auto_confirm"]["reason"],
        json!("agent_session_not_idle"),
        "{running}"
    );
    assert_eq!(running["confirmed"], json!(false));

    agent.set_running(&session_id, false);
    agent.push_pending(
        &session_id,
        "call-auto-guard",
        "write_file",
        json!({ "path": "webxui/pages/guard-home.svelte" }),
    );
    let pending = check();
    assert_eq!(
        pending["auto_confirm"]["reason"],
        json!("agent_session_not_idle"),
        "{pending}"
    );
    assert_eq!(pending["confirmed"], json!(false));

    agent.state.lock().unwrap().pending.clear();
    agent.push_interaction(
        &session_id,
        json!({
            "kind": "question",
            "interactionId": "auto-guard-question",
            "sourceMessageIndex": 1,
            "ordinal": 1,
            "title": "Agent 仍在等待回答",
            "multiple": false,
            "options": [{ "id": "a", "label": "A" }]
        }),
    );
    let question_pending = check();
    assert_eq!(
        question_pending["auto_confirm"]["reason"],
        json!("agent_session_not_idle"),
        "{question_pending}"
    );
    assert_eq!(question_pending["confirmed"], json!(false));

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn g2_auto_confirmation_keeps_manual_fallback_on_build_and_screenshot_failure() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({ "project_id": "p1", "body": "G2 失败路径" }),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id")
        .to_string();
    call_ok(
        &wb,
        &host,
        "wb_prototype_page_save",
        json!({
            "project_id": "p1",
            "requirement_id": requirement_id,
            "page": {
                "name": "failure-home",
                "title": "failure-home",
                "source": "<main data-wx-id=\"root\">failure-home</main>"
            }
        }),
    );
    let project = store::project(&paths, "p1").expect("project");
    let build_error = super::source_baseline::auto_confirm_requirement_with(
        &wb,
        &host,
        &paths,
        &project,
        &requirement_id,
        |_, _| Ok(json!({ "ok": false, "stage": "build", "error": "synthetic build failure" })),
    )
    .expect_err("build failure should stay manual");
    assert!(build_error.contains("G2 自动确认前构建失败"), "{build_error}");
    assert!(!super::prototype::has_confirmation_for(&project, &requirement_id));

    *host.preview_base.lock().unwrap() = Some("http://127.0.0.1:4321".to_string());
    let screenshot_error = super::source_baseline::auto_confirm_requirement_with(
        &wb,
        &host,
        &paths,
        &project,
        &requirement_id,
        |_, _| Ok(json!({ "ok": true })),
    )
    .expect_err("missing screenshot should stay manual");
    assert!(screenshot_error.contains("截图"), "{screenshot_error}");
    assert!(!super::prototype::has_confirmation_for(&project, &requirement_id));
    assert!(!workspace
        .join(".workbench/prototype-confirmations")
        .join(format!("{requirement_id}.json"))
        .exists());

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn g2_auto_confirmation_is_skipped_for_headless_projects() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("headless-workspace");
    call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": workspace.to_string_lossy(),
            "title": "Headless",
            "kind": "complex",
            "headless": true
        }),
    );
    fs::create_dir_all(workspace.join("webxui/pages")).unwrap();
    fs::write(
        workspace.join("webxui/pages/headless-home.svelte"),
        "<main data-wx-id=\"root\">headless</main>",
    )
    .unwrap();
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({ "project_id": "p1", "body": "headless G2" }),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G2": true } }
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({
            "project_id": "p1",
            "stage": "prototype",
            "requirement_id": requirement_id
        }),
    );
    assert_eq!(checked["confirmed"], json!(false), "{checked}");
    assert!(checked["auto_confirm"].is_null(), "{checked}");
    assert!(host.screenshot_urls.lock().unwrap().is_empty());

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn g2_auto_confirmation_is_skipped_for_self_hosted_ui_projects() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let workspace = temp_dir("self-ui-g2-workspace");
    call_ok(
        &wb,
        &host,
        "wb_project_create",
        json!({
            "project_id": "p1",
            "workspace": workspace.to_string_lossy(),
            "title": "Self UI",
            "kind": "complex",
            "self_hosted_ui": true
        }),
    );
    fs::create_dir_all(workspace.join("package/payload/web")).unwrap();
    fs::write(
        workspace.join("package/payload/web/index.html"),
        "<!doctype html><title>WebASM</title>",
    )
    .unwrap();
    fs::create_dir_all(workspace.join("webxui/pages")).unwrap();
    fs::write(
        workspace.join("webxui/pages/self-ui-home.svelte"),
        "<main data-wx-id=\"root\">self ui</main>",
    )
    .unwrap();
    let manifest_path = workspace.join("package/manifest.json");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["ui"] = json!({"type": "web", "entry": "index.html"});
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    let requirement = call_ok(
        &wb,
        &host,
        "wb_requirements_create",
        json!({ "project_id": "p1", "body": "self-ui G2" }),
    );
    let requirement_id = requirement["requirement"]["id"]
        .as_str()
        .expect("requirement id");
    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "gates": { "G2": true } }
        }),
    );
    let checked = call_ok(
        &wb,
        &host,
        "wb_stage_check",
        json!({
            "project_id": "p1",
            "stage": "prototype",
            "requirement_id": requirement_id
        }),
    );
    assert_eq!(checked["confirmed"], json!(false), "{checked}");
    assert!(checked["auto_confirm"].is_null(), "{checked}");
    assert!(host.screenshot_urls.lock().unwrap().is_empty());
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn auto_flow_submit_retries_until_the_flow_engine_accepts_the_answer() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = Arc::new(FakeHost::default());
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let submit_host = Arc::clone(&host);
    let submit_attempts = Arc::clone(&attempts);
    let decision = json!({
        "source": "flow.on_pause",
        "resolver": { "kind": "rule", "auto": true },
        "answer": { "value": "approve" },
        "links": { "run_id": "run-deferred", "wait_id": "gate1#1" }
    });
    let task = super::schedule_auto_flow_submit(&wb, &decision, move |arguments| {
        let attempt = submit_attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt < 3 {
            return Err("flow is still inside on_pause".to_string());
        }
        super::FlowHost::submit_run(submit_host.as_ref(), arguments)
    })
    .expect("schedule deferred submit");
    let task_id = task["id"].as_str().expect("task id").to_string();
    let mut finished = Value::Null;
    for _ in 0..200 {
        finished = call_ok(&wb, &FakeHost::default(), "wb_tasks_get", json!({ "id": task_id }))["task"].clone();
        if matches!(finished["state"].as_str(), Some("completed" | "failed" | "cancelled")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(finished["state"], json!("completed"), "{finished}");
    assert_eq!(finished["result"]["ok"], json!(true), "{finished}");
    assert_eq!(finished["result"]["attempts"], json!(3), "{finished}");
    let submitted = host.submits.lock().unwrap().clone();
    assert_eq!(submitted.len(), 1, "{submitted:?}");
    assert_eq!(submitted[0]["id"], json!("run-deferred"));
    assert_eq!(submitted[0]["wait_id"], json!("gate1#1"));
    assert_eq!(submitted[0]["values"]["ok"], json!(true));
    assert_eq!(submitted[0]["values"]["answer"], json!("approve"));

    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn execution_open_applies_project_agent_tool_auto_approval() {
    let paths = paths();
    let agent = Arc::new(FakeAgent::default());
    let wb = agent_workbench(&paths, Arc::clone(&agent));
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let first = open_execution(&wb, &host, "tool-auto-off-before");
    let first_session = first["execution"]["session_id"]
        .as_str()
        .expect("first session")
        .to_string();
    assert!(!agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_set_options"
            && arguments["session_id"] == json!(first_session)
    }));

    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "tools": { "auto_approve": true } }
        }),
    );
    agent.add_manual_session("session-fake-manual");
    let foreign = call_err(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "requirement",
            "idempotency_key": "tool-auto-manual",
            "session_id": "session-fake-manual"
        }),
    );
    assert!(
        foreign.contains("不是该项目已有的 WebXUI 执行会话"),
        "{foreign}"
    );
    assert!(!agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_set_options"
            && arguments["session_id"] == json!("session-fake-manual")
    }));

    let shared = open_execution_with_session(&wb, &host, "p1", "tool-auto-shared", &first_session);
    assert_eq!(shared["execution"]["session_id"], json!(first_session));
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_set_options"
            && arguments["session_id"] == json!(first_session)
            && arguments["auto_approve"] == json!(true)
    }));

    let reopened = open_execution(&wb, &host, "tool-auto-off-before");
    assert_eq!(reopened["created"], json!(false));
    assert_eq!(reopened["execution"]["session_id"], json!(first_session));
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_set_options"
            && arguments["session_id"] == json!(first_session)
            && arguments["auto_approve"] == json!(true)
    }));

    let second = open_execution(&wb, &host, "tool-auto-on");
    let second_session = second["execution"]["session_id"]
        .as_str()
        .expect("second session")
        .to_string();
    assert!(agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_set_options"
            && arguments["session_id"] == json!(second_session)
            && arguments["auto_approve"] == json!(true)
    }));
    agent.fail_session_set_options(true);
    let failure = call_err(
        &wb,
        &host,
        "wb_agent_execution_open",
        json!({
            "project_id": "p1",
            "stage": "development",
            "idempotency_key": "tool-auto-on"
        }),
    );
    assert!(
        failure.contains("设置 Agent 工具自动审批失败") && failure.contains("fake session_set_options failure"),
        "{failure}"
    );
    agent.fail_session_set_options(false);

    call_ok(
        &wb,
        &host,
        "wb_project_auto_approval_set",
        json!({
            "project_id": "p1",
            "auto_approval": { "tools": { "auto_approve": false } }
        }),
    );
    let third = open_execution(&wb, &host, "tool-auto-off-after");
    let third_session = third["execution"]["session_id"]
        .as_str()
        .expect("third session")
        .to_string();
    assert!(!agent.calls().iter().any(|(capability, arguments)| {
        capability == "session_set_options"
            && arguments["session_id"] == json!(third_session)
    }));

    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

mod review_tests;
mod reconcile_tests;
mod recovery_tests;
mod prompt_tests;
mod skip_tests;
mod quality_fast_tests;
mod serial_gate_tests;

#[test]
fn flow_worktree_prepare_is_idempotent_and_does_not_touch_old_execution_path() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "一", "todo", &[], None), (2, "二", "todo", &[], None)],
    ));
    let wb = workbench_with_tracker(&paths, tracker.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");

    let one = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    assert_eq!(one["worktree_key"], json!("1"));
    assert_eq!(one["worktree_branch"], json!("ticket/1"));
    assert_eq!(one["serial_session"], json!(false));
    assert!(workspace.join(".worktrees").join("1").is_dir());
    let two = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "2"}),
    );
    assert_eq!(two["worktree_key"], json!("2"));
    assert_ne!(one["worktree_path"], two["worktree_path"]);
    let again = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    assert_eq!(again["worktree_path"], one["worktree_path"]);
    assert_eq!(again["worktree_branch"], one["worktree_branch"]);
    assert_eq!(tracker.ticket_status("demo-app", 1), "todo");
    assert_eq!(tracker.ticket_status("demo-app", 2), "todo");
    assert!(
        super::agent::list_executions(&paths).is_empty(),
        "worktree 准备不得写旧 execution"
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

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
fn flow_ticket_project_updates_deck_status_labels_and_comments_idempotently() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "一", "todo", &[], None)],
    ));
    let wb = workbench_with_tracker(&paths, tracker.clone());
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let doing = call_ok(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "status": "doing",
            "comment": "开始实施",
            "add_labels": ["doing"],
            "remove_labels": ["ready-for-agent"]
        }),
    );
    assert_eq!(doing["changed"], json!(true));
    assert_eq!(tracker.ticket_status("demo-app", 1), "claimed");
    assert!(tracker.comments().iter().any(|(key, comment)| {
        key == "1" && comment == "开始实施"
    }));
    let listed = call_ok(
        &wb,
        &host,
        "wb_tickets_list",
        json!({"project_id": "p1"}),
    );
    let labels = listed["tickets"][0]["labels"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(labels.iter().any(|label| label == &json!("doing")));
    assert!(!labels.iter().any(|label| label == &json!("ready-for-agent")));
    let again = call_ok(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "status": "doing",
            "add_labels": ["doing"],
            "remove_labels": ["ready-for-agent"]
        }),
    );
    assert_eq!(again["changed"], json!(false));
    assert_eq!(again["revision"], Value::Null);
    let done = call_ok(
        &wb,
        &host,
        "wb_flow_ticket_project",
        json!({"project_id": "p1", "ticket_id": "1", "status": "done", "comment": "验证通过"}),
    );
    assert_eq!(done["ticket"]["status"], json!("done"));
    assert_eq!(tracker.ticket_status("demo-app", 1), "resolved");
    assert!(tracker.comments().iter().any(|(key, comment)| {
        key == "1" && comment == "验证通过"
    }));
    let decisions = call_ok(
        &wb,
        &host,
        "wb_decisions_list",
        json!({"project_id": "p1"}),
    );
    assert_eq!(
        decisions
            .get("decisions")
            .and_then(Value::as_array)
            .map(|rows| rows.len())
            .unwrap_or(0),
        0,
        "票据投影不得创建 Decision"
    );
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn flow_worktree_integrate_merges_commits_and_cleans_independent_worktree() {
    let paths = paths();
    let tracker = FakeTracker::seeded(deck_snapshot(
        "demo-app",
        Some("# spec"),
        &[(1, "一", "todo", &[], None)],
    ));
    let wb = workbench_with_tracker(&paths, tracker);
    let host = FakeHost::default();
    let (_created, workspace) = create_project(&wb, &host, "complex");
    let prepared = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_prepare",
        json!({"project_id": "p1", "ticket_id": "1"}),
    );
    let worktree_path = PathBuf::from(prepared["worktree_path"].as_str().unwrap());
    fs::write(worktree_path.join("flow-ticket.txt"), "flow ticket\n").unwrap();
    let integrated = call_ok(
        &wb,
        &host,
        "wb_flow_worktree_integrate",
        json!({
            "project_id": "p1",
            "ticket_id": "1",
            "worktree_key": prepared["worktree_key"],
            "worktree_path": prepared["worktree_path"],
            "worktree_branch": prepared["worktree_branch"],
            "base_branch": prepared["base_branch"]
        }),
    );
    assert_eq!(integrated["integration"]["merged"], json!(true));
    assert_eq!(integrated["worktree_cleanup"]["removed"], json!(true));
    assert_eq!(integrated["worktree_cleanup"]["branch_removed"], json!(true));
    assert!(workspace.join("flow-ticket.txt").is_file());
    assert!(!worktree_path.exists());
    assert!(
        super::agent::list_executions(&paths).is_empty(),
        "worktree 集成不得写旧 execution"
    );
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
    let held_worktree = super::worktree::lock();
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
fn delivery_start_assigns_effort_and_reuses_an_active_run() {
    let paths = paths();
    let wb = workbench(&paths);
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
    let _ = fs::remove_dir_all(&workspace);
    let _ = fs::remove_dir_all(&paths.data);
}

#[test]
fn requirement_create_with_start_flow_enters_delivery_flow() {
    let paths = paths();
    let wb = workbench(&paths);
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
    let wb = workbench_with_tracker(&paths, tracker.clone());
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
}

#[test]
fn delivery_stage_prompts_render_without_old_decisions_or_leftover_variables() {
    let paths = paths();
    let wb = workbench(&paths);
    let host = FakeHost::default();
    let variables = |workspace: &str| {
        json!({
            "project_id": "p1",
            "requirement_id": "req-0001",
            "effort": "demo-app-req-0001",
            "workspace": workspace
        })
    };
    for (name, marker) in [
        ("delivery-requirement", "G1"),
        ("delivery-prototype", "G2"),
        ("delivery-tickets", "spec-ticket"),
        ("delivery-development", "worktree"),
        ("delivery-quality", "G4"),
    ] {
        let rendered = call_ok(
            &wb,
            &host,
            "wb_prompt_render",
            json!({"name": name, "variables": variables("D:/demo")}),
        );
        let prompt = rendered["prompt"].as_str().expect("prompt");
        assert!(prompt.contains(marker), "{name} missing {marker}: {prompt}");
        assert!(
            !prompt.contains("{{"),
            "{name} has unresolved variables: {prompt}"
        );
        assert!(
            !prompt.contains("wb_decisions_"),
            "{name} should not use old Decisions"
        );
    }
}
