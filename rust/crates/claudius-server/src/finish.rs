//! A handler finishes even when its client goes away (GF76).
//!
//! hyper drops a request's future as soon as it sees the client disconnect,
//! so a tab closed or reloaded at the wrong moment used to stop a handler at
//! whatever `.await` it had reached: a workspace move with the transcripts
//! moved and `rootPath` not, an account switch with the old session closed
//! and no new one. A TS route handler is a promise that nothing cancels: it
//! runs to its end, and only its answer goes nowhere.
//!
//! [`layer`] gives the handlers here the same guarantee. It is the outermost
//! layer of [`crate::app`]. The handler still runs in place, on its
//! connection's task, so nothing changes for a client that stays: the same
//! polls, and no extra task. A handler that panics answers Next's empty 500,
//! as one that throws there: a connection closed without an answer makes a
//! browser send the request again by itself, and a fork or a `!` command
//! would run twice (GF977). When the request is dropped before its answer,
//! what is left of the future moves to a task of its own and runs on.
//! Everything the handler holds (guards, extensions, task-local scopes and
//! spans made inside the layer) moves with it.
//!
//! What still ends with the client:
//!
//! * **Response bodies.** The layer covers a request up to its answer. An SSE
//!   stream's body is hyper's from then on and is dropped at the disconnect,
//!   and an answer nobody waits for is dropped the moment it's made, so a
//!   subscriber is freed either way, as the TS's `req.signal` frees it.
//! * **Request bodies.** An upload cut off by the disconnect reads as an
//!   error, never as a shorter body, so a handler still reading one fails
//!   (`Bytes` rejects before the handler runs, as Next's `finalize()` throws
//!   before the route does).
//! * **Reads passed on to Next** ([`FollowsClient`]): Next has to see the
//!   disconnect itself, because its stream routes end on `req.signal`.
//!
//! At most [`MAX_LEFT`] handlers run on without a client. Past that, a
//! dropped request ends where it stands, as every one did before; a client
//! that stays is never refused or delayed. Next has no such bound.
//!
//! [`Listener`] closes the last gap: a client that sends its request and
//! hangs up at once. It also ends a connection whose first request doesn't
//! come, as Node's server does. [`settled`] and [`wait_for_jobs`] are for the shutdown.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::extract::connect_info::Connected;
use axum::middleware::Next;
use axum::response::Response;
use axum::serve::IncomingStream;
use futures::future::{BoxFuture, FutureExt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Sleep;

/// How many handlers may run on after their client left.
pub const MAX_LEFT: usize = 1024;

/// A permit for each handler running on without a client.
static LEFT: Semaphore = Semaphore::const_new(MAX_LEFT);

/// A request extension: a handler that marks it ends with its client, as
/// every handler did before [`layer`]. For a request handed on to a server
/// that watches the connection itself ([`crate::proxy`]).
#[derive(Clone, Debug, Default)]
pub struct FollowsClient(Arc<AtomicBool>);

impl FollowsClient {
    pub fn mark(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn is_marked(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A request extension, set by a layer outside this one: kept until the
/// handler has ended, wherever it ends (the binary's running-request count).
#[derive(Clone)]
pub struct Keep(pub Arc<dyn std::any::Any + Send + Sync>);

/// `axum::middleware::from_fn` function: see the module doc.
pub async fn layer(mut req: Request, next: Next) -> Response {
    let keep = req.extensions_mut().remove::<Keep>();
    let follows = FollowsClient::default();
    req.extensions_mut().insert(follows.clone());
    let run = async move {
        let _keep = keep;
        let (method, path) = (req.method().clone(), req.uri().path().to_owned());
        let answer = AssertUnwindSafe(next.run(req)).catch_unwind().await;
        answer.unwrap_or_else(|_| {
            tracing::error!(target: claudius_core::log::API, "{method} {path} panicked");
            crate::body::thrown()
        })
    };
    Finish {
        run: Some(Box::pin(run)),
        polling: false,
        follows,
        left: &LEFT,
    }
    .await
}

/// Until no handler runs without its client.
pub async fn settled() {
    while LEFT.available_permits() < MAX_LEFT {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The [`Job`]s under way.
static JOBS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Held by a handler that writes files in several steps (moving chats, an
/// import, a customization's creation, sync, publish or removal), so the
/// exit doesn't come between two of them.
pub struct Job(());

pub fn job() -> Job {
    *JOBS.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    Job(())
}

impl Drop for Job {
    fn drop(&mut self) {
        *JOBS.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        JOBS.1.notify_all();
    }
}

/// Blocks until no [`Job`] is left, or until `end`: one may be stuck in a
/// folder that doesn't answer. Returns how many are left.
pub fn wait_for_jobs(end: Instant) -> usize {
    let jobs = JOBS.0.lock().unwrap_or_else(PoisonError::into_inner);
    let left = end.saturating_duration_since(Instant::now());
    let (jobs, _) = JOBS
        .1
        .wait_timeout_while(jobs, left, |n| *n > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *jobs
}

/// The handler, moved to its own task if it's dropped unfinished.
struct Finish<T: Send + 'static> {
    /// `None` once it has answered.
    run: Option<BoxFuture<'static, T>>,
    /// Set across each poll, so it's still set after one that panicked.
    polling: bool,
    follows: FollowsClient,
    left: &'static Semaphore,
}

impl<T: Send + 'static> Future for Finish<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let this = &mut *self;
        let run = this.run.as_mut().expect("polled after it answered");
        this.polling = true;
        let polled = run.as_mut().poll(cx);
        this.polling = false;
        if polled.is_ready() {
            this.run = None;
        }
        polled
    }
}

impl<T: Send + 'static> Drop for Finish<T> {
    fn drop(&mut self) {
        let Some(run) = self.run.take() else {
            return;
        };
        // A handler that panicked can't be polled again.
        if self.polling || self.follows.is_marked() {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let Ok(permit) = self.left.try_acquire() else {
            tracing::warn!("too many requests left running by their clients: one was cancelled");
            return;
        };
        rt.spawn(async move {
            // Until the answer is dropped too, a stream's subscriber with it.
            let _permit = permit;
            drop(run.await);
        });
    }
}

/// A listener whose connections report their end one poll late.
///
/// A client can send a request and hang up before the server first looks at
/// the connection. hyper then reads the request and the end of the stream in
/// one go and drops the request before its handler was ever polled, so
/// [`layer`] never sees it. Node runs the handler. Holding the end (or the
/// error) back until the next poll lets hyper start the handler in between.
///
/// A connection also has [`FIRST_REQUEST`] to send its first request, as
/// Node's `headersTimeout` has it. Once [`Accepted`] is marked, nothing here
/// ends it any more: a stream may be quiet and a browser's connection idle
/// for as long as they like. Serve with
/// `into_make_service_with_connect_info::<Accepted>()`, so the guard can.
pub struct Listener<L> {
    inner: L,
    first_request: Duration,
    waiting: Arc<Semaphore>,
}

/// Node's `headersTimeout`.
pub const FIRST_REQUEST: Duration = Duration::from_secs(60);

/// For [`Listener::with_limits`].
const WAITING: usize = 512;

impl<L> Listener<L> {
    pub fn new(inner: L) -> Self {
        Self::with_limits(inner, FIRST_REQUEST, WAITING)
    }

    pub fn with_limits(inner: L, first_request: Duration, waiting: usize) -> Self {
        Listener {
            inner,
            first_request,
            waiting: Arc::new(Semaphore::new(waiting)),
        }
    }
}

impl<L: axum::serve::Listener<Addr = SocketAddr>> axum::serve::Listener for Listener<L> {
    type Io = LateEnd<L::Io>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (io, addr) = self.inner.accept().await;
            let loopback = addr.ip().to_canonical().is_loopback();
            let place = if loopback {
                None
            } else {
                match self.waiting.clone().try_acquire_owned() {
                    Ok(place) => Some(place),
                    Err(_) => continue,
                }
            };
            let accepted = Accepted(Arc::new(First {
                loopback,
                came: AtomicBool::new(false),
                place: Mutex::new(place),
            }));
            let io = LateEnd {
                io,
                end: None,
                first: Some(Box::pin(tokio::time::sleep(self.first_request))),
                accepted,
            };
            return (io, addr);
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

/// Whether a connection's first request has come; a request finds its
/// connection's as `ConnectInfo<Accepted>`.
#[derive(Clone)]
pub struct Accepted(Arc<First>);

struct First {
    loopback: bool,
    came: AtomicBool,
    place: Mutex<Option<OwnedSemaphorePermit>>,
}

impl Accepted {
    #[cfg(test)]
    pub(crate) fn of(loopback: bool) -> Accepted {
        Accepted(Arc::new(First {
            loopback,
            came: AtomicBool::new(true),
            place: Mutex::default(),
        }))
    }

    /// Whether the other end is on this machine.
    pub(crate) fn is_loopback(&self) -> bool {
        self.0.loopback
    }

    pub fn mark(&self) {
        if !self.0.came.swap(true, Ordering::Relaxed) {
            let mut place = self.0.place.lock().unwrap_or_else(PoisonError::into_inner);
            place.take();
        }
    }
}

impl<L> Connected<IncomingStream<'_, Listener<L>>> for Accepted
where
    L: axum::serve::Listener<Addr = SocketAddr>,
{
    fn connect_info(stream: IncomingStream<'_, Listener<L>>) -> Self {
        stream.io().accepted.clone()
    }
}

/// See [`Listener`].
pub struct LateEnd<I> {
    io: I,
    /// How the stream ended, held back for the next read.
    end: Option<io::Result<()>>,
    /// The first request's time, until it came.
    first: Option<Pin<Box<Sleep>>>,
    accepted: Accepted,
}

impl<I> LateEnd<I> {
    /// Nothing to read: is the first request late?
    fn wait(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.accepted.0.came.load(Ordering::Relaxed) {
            self.first = None;
        }
        let late = self
            .first
            .as_mut()
            .is_some_and(|t| t.as_mut().poll(cx).is_ready());
        if late {
            Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
        } else {
            Poll::Pending
        }
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for LateEnd<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(end) = self.end.take() {
            // A second read after a clean end finds it again on the socket.
            return Poll::Ready(end);
        }
        let (before, room) = (buf.filled().len(), buf.remaining());
        let Poll::Ready(read) = Pin::new(&mut self.io).poll_read(cx, buf) else {
            return self.wait(cx);
        };
        if read.is_ok() && (buf.filled().len() > before || room == 0) {
            return Poll::Ready(read);
        }
        self.end = Some(read);
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for LateEnd<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::oneshot;

    use super::*;

    fn cap(n: usize) -> &'static Semaphore {
        Box::leak(Box::new(Semaphore::new(n)))
    }

    /// A handler that says how it ended: `Ok` when it ran to its end, an
    /// error when it was dropped.
    fn handler(
        left: &'static Semaphore,
    ) -> (
        Finish<()>,
        FollowsClient,
        oneshot::Sender<()>,
        oneshot::Receiver<()>,
    ) {
        let (gate, opened) = oneshot::channel::<()>();
        let (done, ended) = oneshot::channel();
        let follows = FollowsClient::default();
        let f = Finish {
            run: Some(Box::pin(async move {
                let _ = opened.await;
                let _ = done.send(());
            })),
            polling: false,
            follows: follows.clone(),
            left,
        };
        (f, follows, gate, ended)
    }

    #[tokio::test]
    async fn past_the_bound_a_dropped_handler_ends_and_a_slot_comes_back() {
        let left = cap(1);
        let (mut a, _, open_a, a_ended) = handler(left);
        let (mut b, _, _open_b, b_ended) = handler(left);
        assert!(futures::poll!(&mut a).is_pending());
        assert!(futures::poll!(&mut b).is_pending());
        drop(a);
        drop(b);
        assert!(b_ended.await.is_err(), "past the bound: cancelled");
        assert_eq!(left.available_permits(), 0);
        open_a.send(()).unwrap();
        a_ended.await.expect("within the bound: ran to its end");
        while left.available_permits() == 0 {
            tokio::task::yield_now().await;
        }
        // One that answered in place takes no slot.
        let (c, _, open_c, _) = handler(left);
        open_c.send(()).unwrap();
        c.await;
        assert_eq!(left.available_permits(), 1);
    }

    #[tokio::test]
    async fn one_that_follows_its_client_ends_with_it() {
        let left = cap(1);
        let (mut f, follows, _gate, ended) = handler(left);
        assert!(futures::poll!(&mut f).is_pending());
        follows.mark();
        drop(f);
        assert!(ended.await.is_err());
        assert_eq!(left.available_permits(), 1);
    }

    /// Polling it again would panic a second time, on a task of its own.
    #[tokio::test]
    async fn a_panicked_handler_is_not_resumed() {
        let left = cap(1);
        let f = Finish::<()> {
            run: Some(Box::pin(async { panic!("the handler failed") })),
            polling: false,
            follows: FollowsClient::default(),
            left,
        };
        assert!(tokio::spawn(f).await.unwrap_err().is_panic());
        assert_eq!(left.available_permits(), 1);
    }

    #[tokio::test]
    async fn the_end_of_a_connection_comes_one_poll_late() {
        use tokio::io::AsyncReadExt;
        let mut io = LateEnd {
            io: &b"hi"[..],
            end: None,
            first: None,
            accepted: Accepted(Arc::new(First {
                loopback: true,
                came: AtomicBool::new(true),
                place: Mutex::new(None),
            })),
        };
        let mut buf = [0u8; 8];
        assert_eq!(io.read(&mut buf).await.unwrap(), 2);
        assert!(futures::poll!(Box::pin(io.read(&mut buf))).is_pending());
        assert_eq!(io.read(&mut buf).await.unwrap(), 0);
        assert_eq!(io.read(&mut buf).await.unwrap(), 0, "still at its end");
    }
}
