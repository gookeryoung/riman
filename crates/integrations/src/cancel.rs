//! 取消令牌：长操作（clone / fetch / 下载）共用的协作式取消。
//!
//! 用 `watch` 而不是 `AtomicBool`：等待方需要一个「被唤醒」的异步信号，
//! 否则取消后必须靠轮询才能退出。git2 的回调是同步的，用 `is_cancelled` 轮询；
//! HTTP 下载是异步的，用 `cancelled()` 等待。

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

/// 可克隆的取消句柄。所有克隆共享同一个状态。
#[derive(Clone, Debug)]
pub struct CancelToken {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    /// 请求取消；重复调用无副作用。
    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// 等待取消；已经取消时立即返回。
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        // 发送端由 token 自身持有，不会提前关闭；关闭也按取消处理。
        let _ = rx.changed().await;
    }
}

/// 睡眠，但可被取消打断；返回 `false` 表示被取消。
pub async fn sleep_or_cancel(duration: Duration, cancel: Option<&CancelToken>) -> bool {
    match cancel {
        None => {
            tokio::time::sleep(duration).await;
            true
        }
        Some(token) => tokio::select! {
            _ = tokio::time::sleep(duration) => true,
            _ = token.cancelled() => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_is_shared_between_clones() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
    }

    #[tokio::test]
    async fn cancelled_resolves_after_cancel() {
        let token = CancelToken::new();
        let waiter = token.clone();
        let handle = tokio::spawn(async move { waiter.cancelled().await });
        token.cancel();
        handle.await.expect("等待取消");
    }

    #[tokio::test]
    async fn sleep_reports_cancellation() {
        let token = CancelToken::new();
        token.cancel();
        let completed = sleep_or_cancel(Duration::from_secs(60), Some(&token)).await;
        assert!(!completed);
    }
}
