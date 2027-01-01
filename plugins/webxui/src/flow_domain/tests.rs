//! flow 领域动作 provider 单测：用替身验证构建/发布接线与进程内资源串行。

use std::fs;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::Cancel;

use super::*;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempPaths {
    inner: Paths,
    root: PathBuf,
}

impl Deref for TempPaths {
    type Target = Paths;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl Drop for TempPaths {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn temp_paths() -> TempPaths {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-tmp")
        .join(format!(
            "flow-domain-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
    let _ = fs::remove_dir_all(&root);
    let data = root.join("data");
    fs::create_dir_all(&data).expect("data dir");
    TempPaths {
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

struct GateState {
    entered: usize,
    active: usize,
    max_active: usize,
    release: bool,
}

struct FakeOps {
    gate: Option<Arc<(Mutex<GateState>, Condvar)>>,
    calls: Mutex<Vec<(String, Value)>>,
    fail: Option<String>,
}

impl FakeOps {
    fn recording() -> Self {
        Self {
            gate: None,
            calls: Mutex::new(Vec::new()),
            fail: None,
        }
    }

    fn gated() -> (Self, Arc<(Mutex<GateState>, Condvar)>) {
        let gate = Arc::new((
            Mutex::new(GateState {
                entered: 0,
                active: 0,
                max_active: 0,
                release: false,
            }),
            Condvar::new(),
        ));
        (
            Self {
                gate: Some(gate.clone()),
                calls: Mutex::new(Vec::new()),
                fail: None,
            },
            gate,
        )
    }

    fn record(&self, name: &str, arguments: &Value) {
        self.calls
            .lock()
            .unwrap()
            .push((name.to_string(), arguments.clone()));
    }
}

impl FlowOps for FakeOps {
    fn template_build(&self, arguments: Value, _cancel: &Cancel) -> Result<Value, String> {
        self.record("build", &arguments);
        if let Some(fail) = &self.fail {
            return Err(fail.clone());
        }
        Ok(json!({"ok": true, "task": "fake-build", "arguments": arguments}))
    }

    fn publish_sync(&self, arguments: Value, _cancel: &Cancel) -> Result<Value, String> {
        self.record("publish", &arguments);
        if let Some(fail) = &self.fail {
            return Err(fail.clone());
        }
        if let Some(gate) = &self.gate {
            let (lock, condvar) = &**gate;
            let mut state = lock.lock().unwrap();
            state.entered += 1;
            state.active += 1;
            state.max_active = state.max_active.max(state.active);
            condvar.notify_all();
            while !state.release {
                state = condvar.wait(state).unwrap();
            }
            state.active -= 1;
            drop(state);
            condvar.notify_all();
        }
        Ok(json!({"ok": true, "task": "fake-publish"}))
    }
}

fn wait_until<F: Fn() -> bool>(timeout: Duration, condition: F) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    condition()
}

#[test]
fn build_dispatches_to_injected_ops_synchronously() {
    let paths = temp_paths();
    let workbench = Workbench::for_tests(&paths);
    let actions = WebxuiFlowActions::with_ops(paths.inner.clone(), workbench, FakeOps::recording());
    let outcome = actions.execute(
        "wb_flow_build",
        &json!({"project_id": "p1", "workspace": paths.root.to_string_lossy()}),
        &Cancel::default(),
    );
    match outcome {
        DomainOutcome::Completed(value) => {
            assert_eq!(value["ok"], json!(true));
            assert_eq!(value["task"], json!("fake-build"));
        }
        other => panic!("expected completed, got {other:?}"),
    }
    let calls = actions.ops.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "build");
    assert_eq!(calls[0].1["project_id"], json!("p1"));
}

#[test]
fn publish_serializes_same_app_and_allows_different_apps_in_parallel() {
    let paths = temp_paths();
    let workbench = Workbench::for_tests(&paths);
    let (ops, gate) = FakeOps::gated();
    let actions = Arc::new(WebxuiFlowActions::with_ops(
        paths.inner.clone(),
        workbench,
        ops,
    ));
    let first = {
        let actions = actions.clone();
        thread::spawn(move || {
            actions.execute(
                "wb_flow_publish",
                &json!({"id": "flow-publish-same", "target": {}}),
                &Cancel::default(),
            )
        })
    };
    assert!(wait_until(Duration::from_secs(5), || {
        gate.0.lock().unwrap().entered == 1
    }));
    let second = {
        let actions = actions.clone();
        thread::spawn(move || {
            actions.execute(
                "wb_flow_publish",
                &json!({"id": "flow-publish-same", "target": {}}),
                &Cancel::default(),
            )
        })
    };
    thread::sleep(Duration::from_millis(120));
    assert_eq!(gate.0.lock().unwrap().entered, 1, "同一 app 的发布必须串行");
    let third = {
        let actions = actions.clone();
        thread::spawn(move || {
            actions.execute(
                "wb_flow_publish",
                &json!({"id": "flow-publish-other", "target": {}}),
                &Cancel::default(),
            )
        })
    };
    assert!(
        wait_until(Duration::from_secs(5), || {
            let state = gate.0.lock().unwrap();
            state.entered == 2 && state.active == 2
        }),
        "不同 app 的发布可并行占住各自资源"
    );
    {
        let mut state = gate.0.lock().unwrap();
        state.release = true;
        gate.1.notify_all();
    }
    for handle in [first, second, third] {
        match handle.join().expect("thread") {
            DomainOutcome::Completed(value) => assert_eq!(value["ok"], json!(true)),
            other => panic!("expected completed, got {other:?}"),
        }
    }
    let state = gate.0.lock().unwrap();
    assert_eq!(
        state.max_active, 2,
        "同 app 串行、不同 app 并行，最大并发应为 2"
    );
    assert_eq!(state.entered, 3);
}

#[test]
fn publish_failure_maps_to_failed_and_cancel_maps_to_cancelled() {
    let paths = temp_paths();
    let workbench = Workbench::for_tests(&paths);
    let actions = WebxuiFlowActions::with_ops(
        paths.inner.clone(),
        workbench,
        FakeOps {
            gate: None,
            calls: Mutex::new(Vec::new()),
            fail: Some("publish exploded".to_string()),
        },
    );
    match actions.execute(
        "wb_flow_publish",
        &json!({"id": "flow-publish-fail", "target": {}}),
        &Cancel::default(),
    ) {
        DomainOutcome::Failed { detail, .. } => assert!(detail.contains("publish exploded")),
        other => panic!("expected failed, got {other:?}"),
    }
    let cancelled = Cancel::default();
    cancelled.cancel();
    match actions.execute(
        "wb_flow_publish",
        &json!({"id": "flow-publish-fail", "target": {}}),
        &cancelled,
    ) {
        DomainOutcome::Cancelled => {}
        other => panic!("expected cancelled, got {other:?}"),
    }
}

#[test]
fn unsupported_capability_is_rejected_without_calling_ops() {
    let paths = temp_paths();
    let workbench = Workbench::for_tests(&paths);
    let actions = WebxuiFlowActions::with_ops(paths.inner.clone(), workbench, FakeOps::recording());
    match actions.execute("wb_capability_removed", &json!({}), &Cancel::default()) {
        DomainOutcome::Failed { class, .. } => assert_eq!(class, "unsupported_capability"),
        other => panic!("expected failed, got {other:?}"),
    }
    assert!(actions.ops.calls.lock().unwrap().is_empty());
}

#[test]
fn resource_locker_waits_atomically_for_all_keys() {
    let locker = Arc::new(ResourceLocker::default());
    let held = locker.lock_many(&["a".to_string(), "b".to_string()]);
    let locker_in = locker.clone();
    let acquired = Arc::new(AtomicU64::new(0));
    let acquired_in = acquired.clone();
    let handle = thread::spawn(move || {
        let _guard = locker_in.lock("b");
        acquired_in.store(1, Ordering::SeqCst);
    });
    thread::sleep(Duration::from_millis(80));
    assert_eq!(acquired.load(Ordering::SeqCst), 0);
    drop(held);
    handle.join().unwrap();
    assert_eq!(acquired.load(Ordering::SeqCst), 1);
}
