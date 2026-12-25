//! The `tools/call` worker pool both protocol loops share.
//!
//! Neither read loop runs a capability itself: it enqueues the call and goes
//! back to reading. That is what keeps `svcd.ping`, `svcd.status`, shutdown and
//! (on protocol 3) raw frames flowing while a slow capability is in flight.
//!
//! The pending counter is what makes a stop drain the queue instead of dropping
//! the tail of it: the loop stops accepting work, then waits for what it already
//! accepted, up to the host's stop budget.

use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::{
    reply_error, reply_result, CallCancel, Cancel, Context, HostNotice, ParallelPlugin, Plugin,
    ToolOutcome, QUEUE_DEPTH, WORKER_THREADS,
};

/// Worker threads for one service. `SVCD_PLUGIN_WORKERS` overrides the default;
/// the service inherits the daemon's environment (only hooks are cleared), so
/// exporting it before `svcd` starts is enough. Clamped: 1..=64.
fn worker_threads() -> usize {
    configured(
        std::env::var("SVCD_PLUGIN_WORKERS").ok().as_deref(),
        WORKER_THREADS,
        1,
        64,
    )
}

/// Queue depth for pending calls. `SVCD_PLUGIN_QUEUE` overrides it, 1..=4096.
fn queue_depth() -> usize {
    configured(
        std::env::var("SVCD_PLUGIN_QUEUE").ok().as_deref(),
        QUEUE_DEPTH,
        1,
        4096,
    )
}

fn configured(raw: Option<&str>, default: usize, min: usize, max: usize) -> usize {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .map(|value| value.clamp(min, max))
        .unwrap_or(default)
}
use std::collections::HashMap;

pub(crate) struct Job {
    pub id: Value,
    pub name: String,
    pub arguments: Value,
    pub cancel: CallCancel,
}

/// How a worker turns a `tools/call` into an answer.
///
/// Two implementations: the shared `Mutex<Plugin>` serialises
/// `call(&mut self)` behind the lock (`serve`), `Parallel` calls
/// `ParallelPlugin::call(&self)` from every worker at once (`serve_parallel`).
pub(crate) trait Dispatcher: Send + Sync + 'static {
    fn capabilities(&self) -> &'static [&'static str];
    fn invoke(&self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome;
    fn status(&self) -> String;
}

impl<P: Plugin> Dispatcher for Mutex<P> {
    fn capabilities(&self) -> &'static [&'static str] {
        P::CAPABILITIES
    }

    fn invoke(&self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        let mut guard = match self.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.call_cancellable(cancel, name, arguments)
    }

    /// `status()` must never wait behind a running call: a probe that blocks
    /// would report the plugin as dead while it is only busy.
    fn status(&self) -> String {
        match self.try_lock() {
            Ok(guard) => guard.status().unwrap_or_else(|| "running".to_string()),
            Err(_) => "busy".to_string(),
        }
    }
}

/// Wraps a [`ParallelPlugin`] so the pool owns it without a lock.
pub(crate) struct Parallel<P>(pub P);

impl<P: ParallelPlugin> Dispatcher for Parallel<P> {
    fn capabilities(&self) -> &'static [&'static str] {
        P::CAPABILITIES
    }

    fn invoke(&self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        self.0.call_cancellable(cancel, name, arguments)
    }

    fn status(&self) -> String {
        self.0.status().unwrap_or_else(|| "running".to_string())
    }
}

/// What happened to a submitted call. The caller owns the reply in every case.
pub(crate) enum Submit {
    Queued,
    /// The queue is at [`QUEUE_DEPTH`]: answer `-32603` instead of waiting.
    Full(Job),
    /// The workers are gone: stop the loop.
    Closed,
}

pub(crate) struct Pool {
    sender: SyncSender<Job>,
    /// Queued *and* running calls, so draining waits for both.
    pending: Arc<AtomicUsize>,
    /// Per-call cancellation tokens, keyed by JSON-RPC id, so
    /// `notifications/cancelled` can reach the worker running that call.
    inflight: Arc<Mutex<HashMap<String, Cancel>>>,
}

impl Pool {
    pub(crate) fn new<D: Dispatcher>(dispatcher: Arc<D>, id: &str) -> Pool {
        let (sender, receiver) = mpsc::sync_channel::<Job>(queue_depth());
        let receiver = Arc::new(Mutex::new(receiver));
        let pending = Arc::new(AtomicUsize::new(0));
        let inflight = Arc::new(Mutex::new(HashMap::<String, Cancel>::new()));
        for index in 0..worker_threads() {
            let dispatcher = Arc::clone(&dispatcher);
            let receiver = Arc::clone(&receiver);
            let pending = Arc::clone(&pending);
            let inflight = Arc::clone(&inflight);
            let _ = thread::Builder::new()
                .name(format!("{id}-call-{index}"))
                .spawn(move || worker_loop(dispatcher, receiver, pending, inflight));
        }
        Pool {
            sender,
            pending,
            inflight,
        }
    }

    pub(crate) fn submit(
        &self,
        id: Value,
        name: String,
        arguments: Value,
        service: Cancel,
    ) -> Submit {
        // One token per call, so `notifications/cancelled` stops exactly that
        // call; the service token also fires on shutdown.
        let key = id_key(&id);
        let call = Cancel::default();
        self.inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.clone(), call.clone());
        let cancel = CallCancel::new(call, service);
        self.pending.fetch_add(1, Ordering::SeqCst);
        match self.sender.try_send(Job {
            id,
            name,
            arguments,
            cancel,
        }) {
            Ok(()) => Submit::Queued,
            Err(TrySendError::Full(job)) => {
                self.pending.fetch_sub(1, Ordering::SeqCst);
                self.forget(&key);
                Submit::Full(job)
            }
            Err(TrySendError::Disconnected(_)) => {
                self.pending.fetch_sub(1, Ordering::SeqCst);
                self.forget(&key);
                Submit::Closed
            }
        }
    }

    /// The host cancelled one call (`notifications/cancelled`).
    pub(crate) fn cancel(&self, id: &Value) {
        let inflight = self
            .inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cancel) = inflight.get(&id_key(id)) {
            cancel.cancel();
        }
    }

    fn forget(&self, key: &str) {
        self.inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }

    /// Give the accepted calls the stop budget to finish. The host kills the
    /// process group after 10 s regardless, so this never waits forever.
    pub(crate) fn drain(&self, budget: Duration) {
        let deadline = Instant::now() + budget;
        while self.pending.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// JSON-RPC ids are numbers or strings; both key the in-flight table the same
/// way the host keys its pending map.
fn id_key(id: &Value) -> String {
    match id {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn worker_loop<D: Dispatcher>(
    dispatcher: Arc<D>,
    receiver: Arc<Mutex<Receiver<Job>>>,
    pending: Arc<AtomicUsize>,
    inflight: Arc<Mutex<HashMap<String, Cancel>>>,
) {
    loop {
        // The lock is held only while blocking in `recv`, so one worker waits
        // while the others run — concurrency without a second queue type.
        let job = {
            let guard = match receiver.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.recv()
        };
        let Ok(job) = job else { return };
        // A capability that panics must not kill the worker thread: the reply
        // is an error, and the pool keeps all its workers. `AssertUnwindSafe`
        // is fine here because the plugin cannot be observed by the next call
        // until this one returns (the serial path re-locks; the parallel path
        // requires `Sync` and plugin-owned state).
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            dispatcher.invoke(&job.cancel, &job.name, &job.arguments)
        }))
        .unwrap_or_else(|_| ToolOutcome::error(format!("{} panicked", job.name)));
        inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id_key(&job.id));
        crate::reply_result(&job.id, outcome.into_result());
        pending.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What a dispatch decided about the read loop.
pub(crate) enum Action {
    Continue,
    Stop,
}

/// Dispatch one stream-0 JSON-RPC message for either protocol.
///
/// The method set, the reply shapes and the error codes are the contract: a
/// plugin must hear the same answers whichever transport it speaks, so both
/// read loops call this one function.
pub(crate) fn dispatch<D: Dispatcher>(
    frame: &Value,
    context: &Context,
    pool: &Pool,
    dispatcher: &Arc<D>,
) -> Action {
    let id = frame.get("id").cloned().unwrap_or(Value::Null);
    let method = frame.get("method").and_then(Value::as_str).unwrap_or("");
    let params = frame.get("params").cloned().unwrap_or(Value::Null);

    // A frame without a method is the host answering an outbound `svcd.call`;
    // it belongs to the peer's pending table, not to the request dispatcher.
    if frame.get("method").is_none() {
        context.peer().deliver(frame);
        return Action::Continue;
    }

    match method {
        "svcd.ping" => reply_result(&id, json!({ "ok": true })),
        "svcd.status" => {
            let summary = dispatcher.status();
            reply_result(&id, json!({ "summary": summary, "details": {} }));
        }
        "svcd.shutdown" => {
            if !id.is_null() {
                reply_result(&id, Value::Null);
            }
            context.cancel().cancel();
            return Action::Stop;
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !dispatcher.capabilities().contains(&name.as_str()) {
                reply_error(&id, -32602, &format!("unknown tool: {name}"));
                return Action::Continue;
            }
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match pool.submit(id, name, arguments, context.cancel()) {
                Submit::Queued => {}
                Submit::Full(job) => reply_error(&job.id, -32603, "too many concurrent calls"),
                Submit::Closed => return Action::Stop,
            }
        }
        // The host times a call out (and may cancel it explicitly): fire that
        // call's token so the capability can stop early. No reply: this is a
        // notification, and the host already answered the caller.
        "notifications/cancelled" => {
            if let Some(request_id) = params.get("requestId") {
                pool.cancel(request_id);
            }
        }
        "notifications/host_event" => {
            if let (Some(seq), Some(topic)) = (
                params.get("seq").and_then(Value::as_u64),
                params.get("topic").and_then(Value::as_str),
            ) {
                context.push_host_notice(HostNotice::Event {
                    seq,
                    topic: topic.to_string(),
                    payload: params.get("payload").cloned().unwrap_or(Value::Null),
                });
            }
        }
        "notifications/host_event_reset" => {
            if let Some(seq) = params.get("seq").and_then(Value::as_u64) {
                context.push_host_notice(HostNotice::Reset { seq });
            }
        }
        "" => {}
        other => {
            if !id.is_null() {
                reply_error(&id, -32601, &format!("method not found: {other}"));
            }
        }
    }
    Action::Continue
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bounds_are_clamped_and_garbage_falls_back() {
        assert_eq!(configured(None, 4, 1, 64), 4);
        assert_eq!(configured(Some("8"), 4, 1, 64), 8);
        assert_eq!(configured(Some(" 12 "), 4, 1, 64), 12);
        assert_eq!(configured(Some("0"), 4, 1, 64), 1);
        assert_eq!(configured(Some("999"), 4, 1, 64), 64);
        assert_eq!(configured(Some("many"), 4, 1, 64), 4);
        assert_eq!(configured(Some(""), 4, 1, 64), 4);
    }
}
