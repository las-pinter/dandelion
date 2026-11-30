//! Starting an agent: the shell line, the grace watch, and the GUI placement.

use std::time::Duration;

use dandelion_terminals::{SpawnSpec, TerminalBackend, TerminalInfo, TerminalLifecycle};

use super::{AgentsError, SpawnAgentRequest};

/// How long to watch a new terminal before the spawn counts as started.
///
/// A command that dies at once (a typo, a shell function that is not defined)
/// would otherwise vanish: the page lists live agents only, so the owner would
/// see a successful request and no agent.
const SPAWN_GRACE: Duration = Duration::from_millis(1500);
/// The interval between checks while the grace period runs.
const SPAWN_POLL: Duration = Duration::from_millis(50);
/// The total budget for writing the GUI layout, so a stalled core cannot hold
/// the spawn response after the agent is already running.
const PLACEMENT_BUDGET: Duration = Duration::from_secs(5);

/// The command the backend runs: the line through the owner's shell.
pub(super) fn spec(request: &SpawnAgentRequest) -> SpawnSpec {
    let mut spec =
        SpawnSpec::new().argv([interactive_shell(), "-ic".to_owned(), request.line.clone()]);
    spec.cwd.clone_from(&request.cwd);
    if let Some(name) = &request.name {
        spec.name = Some(name.clone());
    }
    spec
}

/// Watches a new terminal long enough to catch a command that dies at once.
///
/// A reporting agent shows up within a fraction of a second; a failing command
/// finishes shortly after it starts. Without the watch an immediate failure
/// would vanish, because the page lists live agents only.
pub(super) async fn watch_started(
    backend: &dyn TerminalBackend,
    info: TerminalInfo,
) -> Result<TerminalInfo, AgentsError> {
    if !backend.reports_exit() {
        return Ok(info);
    }
    let deadline = tokio::time::Instant::now() + SPAWN_GRACE;
    loop {
        match backend.get(&info.id).await {
            Ok(after) if after.lifecycle == TerminalLifecycle::Finished => {
                return Err(AgentsError::exited(after.exit_code));
            }
            // The polled terminal carries the agent kind the page needs.
            Ok(after) if after.agent_kind.is_some() => return Ok(after),
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(%error, "spawn grace check failed");
                return Ok(info);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(info);
        }
        tokio::time::sleep(SPAWN_POLL).await;
    }
}

/// Places the started agent in the GUI layout, logging a failure.
///
/// The agent is already running, so placement must never fail the spawn; the
/// budget also keeps a stalled core from holding the response.
pub(super) async fn place(
    backend: &dyn TerminalBackend,
    info: &TerminalInfo,
    request: &SpawnAgentRequest,
) {
    let tab_name = request
        .name
        .as_deref()
        .unwrap_or_else(|| first_word(&request.line));
    match tokio::time::timeout(PLACEMENT_BUDGET, backend.place_in_layout(info, tab_name)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, terminal = %info.id, "cannot place the agent in the GUI layout");
        }
        Err(_) => {
            tracing::warn!(terminal = %info.id, "the GUI layout did not answer in time");
        }
    }
}

/// The first word of a shell line, as a fallback tab name.
fn first_word(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or("agent")
}

/// The owner's interactive shell, so a line sees their functions and aliases.
///
/// `SHELL` is read from the server's environment; a missing one falls back to
/// bash.
fn interactive_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.trim().is_empty())
        .unwrap_or_else(|| "/bin/bash".to_owned())
}
