use std::fmt;
use std::sync::Arc;

use tokio::sync::watch;

/// 可克隆的取消令牌：调用方取消后，持有同一令牌的异步任务可以观察到取消。
#[derive(Clone)]
pub struct CancelToken {
    inner: Arc<Inner>,
}

struct Inner {
    state: watch::Sender<bool>,
}

impl CancelToken {
    /// 创建未取消的令牌。
    pub fn new() -> Self {
        let (state, _) = watch::channel(false);
        Self {
            inner: Arc::new(Inner { state }),
        }
    }

    /// 发出取消；重复调用无副作用。
    pub fn cancel(&self) {
        self.inner.state.send_replace(true);
    }

    /// 是否已经取消。
    pub fn is_cancelled(&self) -> bool {
        *self.inner.state.borrow()
    }

    /// 等待令牌被取消；已经取消时立即返回。
    pub async fn cancelled(&self) {
        let mut receiver = self.inner.state.subscribe();
        if *receiver.borrow() {
            return;
        }
        while receiver.changed().await.is_ok() {
            if *receiver.borrow() {
                return;
            }
        }
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}
