//! Restarts long-running background tasks that die.
//!
//! The background loops handle their own errors, so a task ends only by a
//! panic, or, for one that should run forever, by an unexpected return.
//! Either way it would otherwise stop silently: live metrics freeze, or the
//! agents list stops updating, until the server restarts.

use std::{future::Future, time::Duration};

/// The wait before a dead task starts again; it bounds a crash loop's log.
const RESTART_DELAY: Duration = Duration::from_secs(5);

/// When a finished task is started again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    /// The task should never end: any exit restarts it.
    Always,
    /// The task ends once its work is done: only a panic restarts it.
    OnPanic,
}

/// Runs `task` in the background and starts a fresh one when it dies.
///
/// `task` builds the future anew for every run, so each run starts from a
/// clean state.
pub fn supervise<F, Fut>(name: &'static str, restart: Restart, task: F)
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    supervise_with(name, restart, RESTART_DELAY, task);
}

/// [`supervise`] with a given restart delay; a test seam.
#[doc(hidden)]
pub fn supervise_with<F, Fut>(name: &'static str, restart: Restart, delay: Duration, task: F)
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    drop(tokio::spawn(async move {
        loop {
            match tokio::spawn(task()).await {
                Ok(()) if restart == Restart::OnPanic => return,
                Ok(()) => tracing::error!(task = name, "a background task ended; restarting"),
                Err(error) if error.is_panic() => {
                    tracing::error!(task = name, %error, "a background task panicked; restarting");
                }
                // Cancelled: the runtime is shutting down.
                Err(_) => return,
            }
            tokio::time::sleep(delay).await;
        }
    }));
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use super::{Restart, supervise_with};

    const DELAY: Duration = Duration::from_millis(1);

    /// Waits until `runs` reaches `want`, or gives up after a second.
    async fn wait_for(runs: &AtomicUsize, want: usize) -> usize {
        for _ in 0..1_000 {
            if runs.load(Ordering::SeqCst) >= want {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        runs.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn a_panicking_task_is_started_again() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&runs);
        supervise_with("test", Restart::OnPanic, DELAY, move || {
            let counter = Arc::clone(&counter);
            async move {
                let run = counter.fetch_add(1, Ordering::SeqCst);
                assert!(run > 0, "first run fails");
            }
        });

        assert_eq!(wait_for(&runs, 2).await, 2);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(
            runs.load(Ordering::SeqCst),
            2,
            "a finished run is not repeated"
        );
    }

    #[tokio::test]
    async fn a_task_meant_to_run_forever_is_started_again_when_it_returns() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&runs);
        supervise_with("test", Restart::Always, DELAY, move || {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });

        assert!(wait_for(&runs, 3).await >= 3);
    }
}
