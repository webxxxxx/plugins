//! 插件后台任务运行时（S2 前置 spike）。
//!
//! 插件的 `serve` 是前台协议循环：默认 `Plugin` 还会把每次能力调用串行在
//! 一把锁后。后台职责（自动 resolver、审批轮询、对账、git 变更集提交、
//! 发布/构建长任务）不能占用这个循环，所以这里提供一个轻量的后台运行时：
//!
//! - **启动**：在插件 `main` 里、`serve` 之前 `BackgroundRuntime::new(&context)`
//!   并从它 `spawn` 常驻或一次性任务；线程由 SDK 启动，不经过能力调用线程。
//! - **停止**：运行时共享 `Context::cancel()`；服务停止时 `serve` 会触发它，
//!   任务应通过 [`TaskContext::cancel`] 协作退出。宿主在进程停止后 10s 会强杀
//!   进程组，所以不依赖任务在退出前收尾。
//! - **持久化与重启**：任务记录原子写到 `<plugin>/data/background-tasks.json`。
//!   下次启动时，仍处于 `running` 的旧任务会被标成 `interrupted`；已完成/失败
//!   的任务保留结果。`idempotency_key` 让重复提交同 kind+key 的任务在
//!   `running`/`completed` 时返回原任务而不是再跑一遍。
//! - **并发上限**：默认 4 个同时运行的任务，超限直接返回错误（不排队）；历史
//!   只保留最近 200 条终态记录。
//! - **完成通知**：任务终态时通过 [`emit`] 发出 `background/task` 通知，宿主
//!   会镜像给该插件的 UI 订阅者；要唤醒 flow，任务里用 [`Peer`] 调
//!   `svcd.flow_run_signal`（webxui 的桥权限由宿主侧 S1 授权）。
//!
//! 长能力不应在能力调用线程里同步做：能力应立刻返回 `{accepted:true,
//! task_id}`，实际工作在后台任务里完成；这样 30s 的调用预算不会切掉长任务。
//! 注意：能力调用本身仍受 `Plugin`/`ParallelPlugin` 的串行/并行约束，宿主调用
//! 作业只改变调用方等待方式，不解除插件级锁；长工作放后台任务、能力立即返回，
//! 才能让同插件其他能力（含 `on_pause` 回调）继续服务。

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{emit, log_error, Cancel, Context};

/// 任务终态通知的方法名；宿主把它镜像给插件 UI 订阅者。
pub const BACKGROUND_TASKS_EVENT: &str = "background/task";
/// 默认同时运行的后台任务数。
pub const DEFAULT_MAX_BACKGROUND_TASKS: usize = 4;
/// 保留的历史终态记录上限。
const MAX_HISTORY: usize = 200;
const TASKS_FILE: &str = "background-tasks.json";

/// 后台任务状态（持久化到磁盘）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Running,
    Completed,
    Failed,
    Interrupted,
    Cancelled,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        !matches!(self, TaskState::Running)
    }
}

/// 一条后台任务的公开视图（也原样写进持久化文件与完成通知）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskInfo {
    pub id: String,
    pub kind: String,
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 任务自己的取消令牌 + 服务停止令牌；两者任一触发都算取消。
#[derive(Clone)]
pub struct TaskCancel {
    task: Cancel,
    service: Cancel,
}

impl TaskCancel {
    pub fn is_cancelled(&self) -> bool {
        self.task.is_cancelled() || self.service.is_cancelled()
    }

    /// 睡眠至时长到或被取消；返回 `true` 表示在等待期间被取消。
    pub fn sleep(&self, duration: Duration) -> bool {
        let step = Duration::from_millis(50);
        let started = Instant::now();
        while !self.is_cancelled() && started.elapsed() < duration {
            let left = duration.saturating_sub(started.elapsed());
            thread::sleep(step.min(left));
        }
        self.is_cancelled()
    }
}

/// 交给任务闭包的上下文：标识、数据目录和取消令牌。
pub struct TaskContext {
    pub id: String,
    pub kind: String,
    pub data_dir: Option<PathBuf>,
    pub cancel: TaskCancel,
}

struct State {
    tasks: Vec<TaskInfo>,
    cancels: HashMap<String, Cancel>,
}

struct Inner {
    state: Mutex<State>,
    done: Condvar,
    data_dir: Option<PathBuf>,
    path: Option<PathBuf>,
    max_concurrent: usize,
    service: Cancel,
    seq: AtomicU64,
}

/// 插件后台任务运行时；廉价克隆（内部 `Arc`）。
#[derive(Clone)]
pub struct BackgroundRuntime {
    inner: Arc<Inner>,
}

impl BackgroundRuntime {
    /// 从插件上下文创建：数据落在 `<plugin>/data`，取消跟服务停止绑定。
    pub fn new(context: &Context) -> BackgroundRuntime {
        BackgroundRuntime::with_limit(context, DEFAULT_MAX_BACKGROUND_TASKS)
    }

    /// 同 [`BackgroundRuntime::new`]，但指定并发上限（至少 1）。
    pub fn with_limit(context: &Context, max_concurrent: usize) -> BackgroundRuntime {
        BackgroundRuntime::with_dir(
            context.data_dir().map(|dir| dir.to_path_buf()),
            context.cancel(),
            max_concurrent,
        )
    }

    /// 显式给数据目录/取消令牌/并发上限的构造器（嵌入与测试用）。
    pub fn with_dir(
        data_dir: Option<PathBuf>,
        cancel: Cancel,
        max_concurrent: usize,
    ) -> BackgroundRuntime {
        let path = data_dir.as_ref().map(|dir| dir.join(TASKS_FILE));
        let mut tasks = load_tasks(path.as_ref());
        let now = now_ms();
        let mut changed = false;
        for task in &mut tasks {
            if task.state == TaskState::Running {
                task.state = TaskState::Interrupted;
                task.error = Some("plugin restarted before the task finished".to_string());
                task.updated_at_ms = now;
                changed = true;
            }
        }
        prune(&mut tasks);
        if changed || path.is_some() {
            persist_locked(&path, &tasks);
        }
        BackgroundRuntime {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    tasks,
                    cancels: HashMap::new(),
                }),
                done: Condvar::new(),
                data_dir,
                path,
                max_concurrent: max_concurrent.max(1),
                service: cancel,
                seq: AtomicU64::new(0),
            }),
        }
    }

    /// 启动一条后台任务并立即返回其视图。
    ///
    /// `idempotency_key` 为 `Some` 时：同 kind + key 的任务若仍 `running` 或已
    /// `completed`，直接返回原任务（不重复执行）；`failed`/`interrupted`/
    /// `cancelled` 视为可重试，会新建任务。并发到上限时返回错误。
    pub fn spawn<F>(
        &self,
        kind: &str,
        idempotency_key: Option<&str>,
        work: F,
    ) -> Result<TaskInfo, String>
    where
        F: FnOnce(TaskContext) -> Result<Value, String> + Send + 'static,
    {
        let kind = kind.trim();
        if kind.is_empty() {
            return Err("background task kind must not be empty".to_string());
        }
        let key = idempotency_key.map(str::to_string);
        let mut guard = lock(&self.inner.state);
        if let Some(key) = key.as_deref() {
            if let Some(existing) = guard.tasks.iter().find(|task| {
                task.kind == kind
                    && task.idempotency_key.as_deref() == Some(key)
                    && matches!(task.state, TaskState::Running | TaskState::Completed)
            }) {
                return Ok(existing.clone());
            }
        }
        let active = guard
            .tasks
            .iter()
            .filter(|task| task.state == TaskState::Running)
            .count();
        if active >= self.inner.max_concurrent {
            return Err(format!(
                "background task limit reached ({active}/{} running)",
                self.inner.max_concurrent
            ));
        }
        let seq = self.inner.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let now = now_ms();
        let id = format!("bg-{now}-{seq}");
        let task_cancel = Cancel::default();
        guard.cancels.insert(id.clone(), task_cancel.clone());
        let info = TaskInfo {
            id: id.clone(),
            kind: kind.to_string(),
            state: TaskState::Running,
            idempotency_key: key,
            created_at_ms: now,
            updated_at_ms: now,
            result: None,
            error: None,
        };
        guard.tasks.push(info.clone());
        prune(&mut guard.tasks);
        persist_locked(&self.inner.path, &guard.tasks);
        drop(guard);

        let inner = Arc::clone(&self.inner);
        let thread_id = id.clone();
        let thread_kind = kind.to_string();
        let service = self.inner.service.clone();
        let task_token = task_cancel.clone();
        let spawned = thread::Builder::new()
            .name(format!("bg-{id}"))
            .spawn(move || {
                let context = TaskContext {
                    id: thread_id.clone(),
                    kind: thread_kind,
                    data_dir: inner.data_dir.clone(),
                    cancel: TaskCancel {
                        task: task_token.clone(),
                        service: service.clone(),
                    },
                };
                let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| work(context)));
                finish(&inner, &thread_id, &task_token, &service, outcome);
            });
        if let Err(error) = spawned {
            let mut guard = lock(&self.inner.state);
            if let Some(task) = guard.tasks.iter_mut().find(|task| task.id == id) {
                task.state = TaskState::Failed;
                task.error = Some(format!("cannot start background thread: {error}"));
                task.updated_at_ms = now_ms();
            }
            guard.cancels.remove(&id);
            persist_locked(&self.inner.path, &guard.tasks);
            return Err(format!("cannot start background task {id}: {error}"));
        }
        Ok(info)
    }

    /// 读一条任务（最新状态）。
    pub fn get(&self, id: &str) -> Option<TaskInfo> {
        let guard = lock(&self.inner.state);
        guard.tasks.iter().find(|task| task.id == id).cloned()
    }

    /// 列出全部保留的任务（旧 → 新）。
    pub fn list(&self) -> Vec<TaskInfo> {
        lock(&self.inner.state).tasks.clone()
    }

    /// 请求取消一条运行中的任务；任务协作退出后状态变为 `cancelled`（返回
    /// `true` 表示信号已发出）。对已终止/未知任务返回 `false`。
    pub fn cancel(&self, id: &str) -> bool {
        let guard = lock(&self.inner.state);
        let Some(task) = guard.tasks.iter().find(|task| task.id == id) else {
            return false;
        };
        if task.state != TaskState::Running {
            return false;
        }
        let Some(token) = guard.cancels.get(id) else {
            return false;
        };
        token.cancel();
        true
    }

    /// 等一条任务到终态或超时；返回当前视图（未知 id 返回 `None`）。
    pub fn wait(&self, id: &str, timeout: Duration) -> Option<TaskInfo> {
        let deadline = Instant::now() + timeout;
        let mut guard = lock(&self.inner.state);
        loop {
            let task = guard.tasks.iter().find(|task| task.id == id)?.clone();
            let left = deadline.saturating_duration_since(Instant::now());
            if task.state.is_terminal() || left.is_zero() {
                return Some(task);
            }
            let (next, _) = self
                .inner
                .done
                .wait_timeout(guard, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next;
        }
    }
}

fn finish(
    inner: &Arc<Inner>,
    id: &str,
    task_cancel: &Cancel,
    service: &Cancel,
    outcome: Result<Result<Value, String>, Box<dyn std::any::Any + Send>>,
) {
    let outcome = match outcome {
        Ok(result) => result,
        Err(_) => Err("background task panicked".to_string()),
    };
    let mut guard = lock(&inner.state);
    guard.cancels.remove(id);
    let Some(task) = guard.tasks.iter_mut().find(|task| task.id == id) else {
        return;
    };
    if task.state == TaskState::Running {
        task.updated_at_ms = now_ms();
        if task_cancel.is_cancelled() {
            task.state = TaskState::Cancelled;
            task.error = Some("background task cancelled".to_string());
        } else {
            match outcome {
                Ok(value) => {
                    task.state = TaskState::Completed;
                    task.result = Some(value);
                }
                Err(_) if service.is_cancelled() => {
                    task.state = TaskState::Interrupted;
                    task.error = Some("plugin stopped before the task finished".to_string());
                }
                Err(error) => {
                    task.state = TaskState::Failed;
                    task.error = Some(error);
                }
            }
        }
    }
    let info = task.clone();
    prune(&mut guard.tasks);
    persist_locked(&inner.path, &guard.tasks);
    inner.done.notify_all();
    drop(guard);
    if let Ok(value) = serde_json::to_value(&info) {
        emit(BACKGROUND_TASKS_EVENT, value);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn load_tasks(path: Option<&PathBuf>) -> Vec<TaskInfo> {
    let Some(path) = path else {
        return Vec::new();
    };
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Vec<TaskInfo>>(&bytes).unwrap_or_else(|error| {
            log_error!(
                "cannot read background tasks {}: {error}",
                path.display()
            );
            Vec::new()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            log_error!(
                "cannot open background tasks {}: {error}",
                path.display()
            );
            Vec::new()
        }
    }
}

fn persist_locked(path: &Option<PathBuf>, tasks: &[TaskInfo]) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            log_error!(
                "cannot create background task dir {}: {error}",
                parent.display()
            );
            return;
        }
    }
    let body = match serde_json::to_vec_pretty(tasks) {
        Ok(body) => body,
        Err(error) => {
            log_error!("cannot encode background tasks: {error}");
            return;
        }
    };
    let temporary = path.with_extension("json.tmp");
    let write = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(&body)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write {
        log_error!(
            "cannot write background tasks {}: {error}",
            temporary.display()
        );
        return;
    }
    if let Err(error) = fs::rename(&temporary, path) {
        log_error!(
            "cannot replace background tasks {}: {error}",
            path.display()
        );
    }
}

fn prune(tasks: &mut Vec<TaskInfo>) {
    if tasks.len() <= MAX_HISTORY {
        return;
    }
    let mut index = 0;
    while tasks.len() > MAX_HISTORY && index < tasks.len() {
        if tasks[index].state.is_terminal() {
            tasks.remove(index);
        } else {
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "svcd-bg-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_task_runs_off_thread_and_persists_completion() {
        let dir = temp_dir("complete");
        let runtime = BackgroundRuntime::with_dir(Some(dir.clone()), Cancel::default(), 4);
        let info = runtime
            .spawn("demo", Some("key-1"), |context| {
                Ok(json!({ "kind": context.kind, "id": context.id }))
            })
            .expect("spawn");
        let done = runtime
            .wait(&info.id, Duration::from_secs(5))
            .expect("task");
        assert_eq!(done.state, TaskState::Completed, "{done:?}");
        assert_eq!(done.result.as_ref().and_then(|value| value["kind"].as_str()), Some("demo"));

        // 新实例（模拟插件重启）读回终态，不把 completed 标成 interrupted。
        let restarted = BackgroundRuntime::with_dir(Some(dir), Cancel::default(), 4);
        let loaded = restarted.get(&info.id).expect("persisted task");
        assert_eq!(loaded.state, TaskState::Completed);
    }

    #[test]
    fn restart_marks_a_running_task_interrupted() {
        let dir = temp_dir("restart");
        let runtime = BackgroundRuntime::with_dir(Some(dir.clone()), Cancel::default(), 4);
        let (tx, rx) = mpsc::channel::<()>();
        let info = runtime
            .spawn("blocked", None, move |_context| {
                let _ = rx.recv();
                Ok(json!({ "done": true }))
            })
            .expect("spawn");
        // 等线程进入运行态（记录已经是 running）。
        assert_eq!(
            runtime.get(&info.id).expect("task").state,
            TaskState::Running
        );
        let restarted = BackgroundRuntime::with_dir(Some(dir), Cancel::default(), 4);
        let loaded = restarted.get(&info.id).expect("persisted task");
        assert_eq!(loaded.state, TaskState::Interrupted, "{loaded:?}");
        assert!(loaded.error.as_deref().unwrap_or("").contains("restarted"));
        // 不释放 tx：旧任务线程在测试进程退出前保持阻塞；这里只验证重启语义。
        drop(tx);
    }

    #[test]
    fn idempotency_and_limit_are_enforced() {
        let dir = temp_dir("limit");
        let runtime = BackgroundRuntime::with_dir(Some(dir), Cancel::default(), 1);
        let info = runtime
            .spawn("job", Some("same"), |context| {
                while !context.cancel.is_cancelled() {
                    context.cancel.sleep(Duration::from_millis(5));
                }
                Err("cancelled".to_string())
            })
            .expect("spawn");
        let again = runtime
            .spawn("job", Some("same"), |_| Ok(json!({})))
            .expect("idempotent spawn");
        assert_eq!(again.id, info.id);
        let over = runtime.spawn("job", Some("other"), |_| Ok(json!({})));
        assert!(over.is_err(), "the concurrent limit must reject a second task");

        assert!(runtime.cancel(&info.id));
        let cancelled = runtime
            .wait(&info.id, Duration::from_secs(5))
            .expect("task");
        assert_eq!(cancelled.state, TaskState::Cancelled, "{cancelled:?}");
        // 取消后腾出名额；failed/interrupted/cancelled 的同 key 任务可以重试。
        let retry = runtime
            .spawn("job", Some("same"), |_| Ok(json!({ "retried": true })))
            .expect("retry after cancel");
        assert_ne!(retry.id, info.id);
        let done = runtime
            .wait(&retry.id, Duration::from_secs(5))
            .expect("retry task");
        assert_eq!(done.state, TaskState::Completed);
    }

    #[test]
    fn a_failed_task_records_its_error() {
        let runtime = BackgroundRuntime::with_dir(None, Cancel::default(), 2);
        let info = runtime
            .spawn("bad", None, |_| Err("boom".to_string()))
            .expect("spawn");
        let done = runtime
            .wait(&info.id, Duration::from_secs(5))
            .expect("task");
        assert_eq!(done.state, TaskState::Failed);
        assert_eq!(done.error.as_deref(), Some("boom"));
    }
}
