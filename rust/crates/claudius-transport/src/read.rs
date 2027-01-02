//! A read on the runtime that ends with whoever asked for it (`fetch` with an
//! `AbortController` the caller aborts): dropping it stops the request, so a
//! newer read of the same thing replaces it. Not for writes: those go on
//! without their caller.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::runtime::Handle;
use tokio::task::{JoinError, JoinHandle};

/// See [`spawn_read`].
pub struct Read<T>(JoinHandle<T>);

/// Runs `read` on `rt`; the answer may be polled from any executor.
pub fn spawn_read<T: Send + 'static>(
    rt: &Handle,
    read: impl Future<Output = T> + Send + 'static,
) -> Read<T> {
    Read(rt.spawn(read))
}

impl<T> Future for Read<T> {
    type Output = Result<T, JoinError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx)
    }
}

impl<T> Drop for Read<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_dropped_read_stops_and_a_kept_one_answers() {
        let rt = Handle::current();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let read = spawn_read(&rt, async move {
            let _open = tx;
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        assert!(rx.try_recv() == Err(tokio::sync::oneshot::error::TryRecvError::Empty));
        drop(read);
        // Its request is gone: the other end closes.
        assert!(rx.await.is_err());
        assert_eq!(spawn_read(&rt, async { 7 }).await.unwrap(), 7);
    }
}
