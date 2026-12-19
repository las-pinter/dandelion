//! Hourly housekeeping: retention prunes that no request path triggers.

use std::time::Duration;

use crate::{
    auth::session::now_millis,
    state::AppState,
    supervisor::{Restart, supervise},
};

/// How often the housekeeping pass runs; the first pass runs at start.
const INTERVAL: Duration = Duration::from_hours(1);

/// Starts the housekeeping task on the current runtime.
///
/// The task is supervised: it stops when the runtime shuts down. A failed
/// pass is logged and retried on the next tick.
pub fn spawn(state: AppState) {
    supervise("maintenance", Restart::Always, move || {
        let state = state.clone();
        async move {
            let mut tick = tokio::time::interval(INTERVAL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                run_once(&state).await;
            }
        }
    });
}

/// One housekeeping pass.
pub async fn run_once(state: &AppState) {
    let now = now_millis();
    match state.audit.prune(now).await {
        Ok(0) => {}
        Ok(deleted) => tracing::info!(deleted, "pruned audit rows past retention"),
        Err(error) => tracing::warn!(%error, "cannot prune the audit log"),
    }
    // A session is otherwise deleted only when its cookie comes back.
    match state.auth.store().delete_expired_sessions(now).await {
        Ok(0) => {}
        Ok(deleted) => tracing::info!(deleted, "deleted expired sessions"),
        Err(error) => tracing::warn!(%error, "cannot delete expired sessions"),
    }
}
