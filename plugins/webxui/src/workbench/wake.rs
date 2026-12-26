//! 进程内后台任务唤醒：宿主事件和内部写入只更新代次并唤醒等待方，
//! 等待方醒来后仍回源查询权威状态，不把事件内容当事实。

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use svcd_plugin::TaskCancel;

const CANCEL_CHECK_INTERVAL_MS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WakeResult {
    Woken,
    Timeout,
    Cancelled,
}

#[derive(Default)]
struct Inner {
    generation: Mutex<u64>,
    ready: Condvar,
}

#[derive(Clone, Default)]
pub(super) struct WorkbenchWake {
    inner: Arc<Inner>,
}

impl WorkbenchWake {
    pub(super) fn generation(&self) -> u64 {
        *self
            .inner
            .generation
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// 任事件/内部写入唤醒所有等待方；等待方醒来后各自回源对账。
    pub(super) fn notify(&self) {
        let mut generation = self
            .inner
            .generation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *generation = generation.wrapping_add(1);
        self.inner.ready.notify_all();
    }

    pub(super) fn wait(
        &self,
        seen: &mut u64,
        cancel: &TaskCancel,
        timeout: Duration,
    ) -> WakeResult {
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                return WakeResult::Cancelled;
            }
            let now = Instant::now();
            let remaining = deadline.saturating_duration_since(now);
            if remaining.is_zero() {
                return WakeResult::Timeout;
            }
            let slice = remaining.min(Duration::from_millis(CANCEL_CHECK_INTERVAL_MS));
            if self.wait_slice(seen, slice) == WakeResult::Woken {
                return WakeResult::Woken;
            }
        }
    }

    fn wait_slice(&self, seen: &mut u64, timeout: Duration) -> WakeResult {
        let guard = self
            .inner
            .generation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *guard != *seen {
            *seen = *guard;
            return WakeResult::Woken;
        }
        let (guard, _) = self
            .inner
            .ready
            .wait_timeout(guard, timeout)
            .unwrap_or_else(|error| error.into_inner());
        if *guard != *seen {
            *seen = *guard;
            return WakeResult::Woken;
        }
        WakeResult::Timeout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_slice_wakes_on_notify_before_timeout() {
        let wake = WorkbenchWake::default();
        let mut seen = wake.generation();
        let notifier = wake.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            notifier.notify();
        });
        assert_eq!(
            wake.wait_slice(&mut seen, Duration::from_secs(5)),
            WakeResult::Woken
        );
        thread.join().expect("notifier");
        assert_eq!(wake.wait_slice(&mut seen, Duration::from_millis(10)), WakeResult::Timeout);
    }

    #[test]
    fn notify_advances_generation_and_wakes_immediately_if_already_changed() {
        let wake = WorkbenchWake::default();
        let mut seen = wake.generation();
        wake.notify();
        assert!(wake.generation() > seen);
        assert_eq!(
            wake.wait_slice(&mut seen, Duration::from_secs(5)),
            WakeResult::Woken
        );
        assert_eq!(seen, wake.generation());
    }
}
