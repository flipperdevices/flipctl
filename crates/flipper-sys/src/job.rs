//! Work run once off the render loop, and its answer.
//!
//! A screen that reads something slow (a listing from a server, a profile from
//! nmcli) or writes something slow (a download, a PD request) hands it to a `Job`
//! and keeps drawing. The loop asks `poll()` each turn; the answer, or each report
//! of a job that streams, comes back in order.
//!
//! Dropping a `Job` cancels it as far as the work allows: the answer is thrown
//! away, and a streaming worker sees `Tell::send` return false and may stop there.
//! A worker that must finish (an install, a profile update) ignores that and runs
//! to its end.
//!
//! `Watch` is the other shape: a value polled at a cadence for as long as a
//! screen is open.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;

/// What a job has for the loop this turn.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll<T> {
    /// An answer, or the next report of a streaming job.
    Ready(T),
    /// Nothing yet.
    Pending,
    /// The worker is gone with nothing more to say: it finished, panicked, or its
    /// thread never started.
    Lost,
}

/// A worker's way back to its `Job`.
pub struct Tell<T> {
    tx: Sender<T>,
    wanted: Arc<AtomicBool>,
}

impl<T> Clone for Tell<T> {
    fn clone(&self) -> Self {
        Self { tx: self.tx.clone(), wanted: Arc::clone(&self.wanted) }
    }
}

impl<T> Tell<T> {
    /// Hand a report over. False once the `Job` is dropped.
    pub fn send(&self, value: T) -> bool {
        self.wanted() && self.tx.send(value).is_ok()
    }

    /// Whether anyone still holds the `Job`.
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }
}

/// One piece of work on a thread of its own.
pub struct Job<T> {
    rx: Receiver<T>,
    wanted: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    /// Run `work` and keep its answer.
    pub fn once(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Self {
        Self::stream(name, move |tell| {
            tell.send(work());
        })
    }

    /// Run `work`, which reports as it goes.
    pub fn stream(name: &str, work: impl FnOnce(&Tell<T>) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let wanted = Arc::new(AtomicBool::new(true));
        let tell = Tell { tx, wanted: Arc::clone(&wanted) };
        detach(name, move || work(&tell));
        Self { rx, wanted }
    }

    /// An answer already in hand, as a job that is done.
    pub fn ready(value: T) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(value);
        Self { rx, wanted: Arc::new(AtomicBool::new(true)) }
    }
}

impl<T> Job<T> {
    /// The next answer or report, if one is in.
    pub fn poll(&self) -> Poll<T> {
        match self.rx.try_recv() {
            Ok(value) => Poll::Ready(value),
            Err(TryRecvError::Empty) => Poll::Pending,
            Err(TryRecvError::Disconnected) => Poll::Lost,
        }
    }

    /// Every report that is in, oldest first.
    pub fn drain(&self) -> impl Iterator<Item = T> + '_ {
        self.rx.try_iter()
    }

    /// The next answer or report, waiting up to `timeout` for it. For a caller that
    /// is itself off the render loop.
    pub fn wait(&self, timeout: std::time::Duration) -> Poll<T> {
        match self.rx.recv_timeout(timeout) {
            Ok(value) => Poll::Ready(value),
            Err(mpsc::RecvTimeoutError::Timeout) => Poll::Pending,
            Err(mpsc::RecvTimeoutError::Disconnected) => Poll::Lost,
        }
    }

    /// Wait for the worker to end, and every report it made. For a caller that is
    /// itself off the render loop.
    pub fn finish(self) -> Vec<T> {
        self.rx.iter().collect()
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.wanted.store(false, Ordering::Relaxed);
    }
}

/// Run `work` on a named thread nobody waits for; whether it started. A thread
/// that cannot start is said once on stderr and the work is dropped, which a `Job`
/// sees as `Lost`.
pub fn detach(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    match std::thread::Builder::new().name(name.into()).spawn(work) {
        Ok(_) => true,
        Err(e) => {
            flipper_log::logline!("job            {name}: cannot start a thread: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait<T>(job: &Job<T>) -> Poll<T> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match job.poll() {
                Poll::Pending if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                other => return other,
            }
        }
    }

    #[test]
    fn once_answers_then_is_lost() {
        let job = Job::once("test-once", || 7);
        assert_eq!(wait(&job), Poll::Ready(7));
        assert_eq!(wait(&job), Poll::Lost);
    }

    #[test]
    fn stream_reports_in_order() {
        let job = Job::stream("test-stream", |tell| {
            for i in 0..3 {
                tell.send(i);
            }
        });
        assert_eq!(wait(&job), Poll::Ready(0));
        assert_eq!(wait(&job), Poll::Ready(1));
        assert_eq!(wait(&job), Poll::Ready(2));
        assert_eq!(wait(&job), Poll::Lost);
    }

    #[test]
    fn a_panic_is_lost() {
        let job: Job<()> = Job::once("test-panic", || panic!("on purpose"));
        assert_eq!(wait(&job), Poll::Lost);
    }

    #[test]
    fn dropping_tells_the_worker() {
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (seen_tx, seen_rx) = mpsc::channel();
        let job = Job::stream("test-drop", move |tell| {
            let _ = go_rx.recv();
            let _ = seen_tx.send((tell.wanted(), tell.send(1)));
        });
        drop(job);
        go_tx.send(()).unwrap();
        assert_eq!(seen_rx.recv_timeout(Duration::from_secs(5)).unwrap(), (false, false));
    }

    #[test]
    fn finish_waits_for_every_report() {
        let job = Job::stream("test-finish", |tell| {
            for i in 0..3 {
                let tell = tell.clone();
                detach("test-fan", move || {
                    std::thread::sleep(Duration::from_millis(5));
                    tell.send(i);
                });
            }
        });
        let mut got = job.finish();
        got.sort();
        assert_eq!(got, [0, 1, 2]);
    }

    #[test]
    fn ready_is_ready() {
        let job = Job::ready("x");
        assert_eq!(job.poll(), Poll::Ready("x"));
        assert_eq!(job.poll(), Poll::Lost);
    }
}
