//! Agent routes: snapshot, actions, spawn, screen, and the attach socket.

use axum::{
    Json, Router,
    extract::{Extension, Path as UrlPath, State, ws::WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use dandelion_terminals::{ScreenText, TerminalInfo};
use serde_json::json;

use super::{
    AgentAction, AgentActionRequest, AgentsError, AgentsSnapshot, SpawnAgentRequest,
    error_code_and_status, ws,
};
use crate::{
    app::ApiError,
    audit::AuditEntry,
    auth::middleware::{RequestUser, error_response, origin_allowed},
    state::AppState,
};

/// The only account this build authenticates.
const ACTOR: &str = "owner";

/// Routes mounted under `/api/agents`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(snapshot))
        .route("/action", post(action))
        .route("/spawn", post(spawn))
        .route("/{terminal}/screen", get(screen))
        .route("/{terminal}/ws", get(upgrade))
}

/// Every live terminal that reports an agent.
#[utoipa::path(
    get,
    path = "/api/agents",
    tag = "agents",
    operation_id = "agents_snapshot",
    responses(
        (status = 200, description = "Agents and the backend descriptor", body = AgentsSnapshot),
        (status = 502, description = "The backend failed", body = ApiError),
        (status = 503, description = "No backend is available", body = ApiError)
    )
)]
pub async fn snapshot(State(state): State<AppState>) -> Response {
    match state.agents.snapshot().await {
        Ok(listing) => {
            // The Claude cache is independent of the terminal backend, so the
            // page still shows sessions while herdr is down.
            Json(AgentsSnapshot::compose(listing, state.claude.snapshot())).into_response()
        }
        Err(error) => agents_error_response(&error),
    }
}

/// Runs one agent action.
#[utoipa::path(
    post,
    path = "/api/agents/action",
    tag = "agents",
    operation_id = "agents_action",
    request_body = AgentActionRequest,
    responses(
        (status = 204, description = "The action ran"),
        (status = 400, description = "A key name is not valid", body = ApiError),
        (status = 404, description = "No such terminal", body = ApiError),
        (status = 409, description = "The agent is blocked or the backend refuses", body = ApiError),
        (status = 502, description = "The backend failed", body = ApiError),
        (status = 503, description = "No backend is available", body = ApiError)
    )
)]
pub async fn action(
    State(state): State<AppState>,
    Json(request): Json<AgentActionRequest>,
) -> Response {
    let result = state.agents.act(&request).await;
    let detail = json!({
        "kind": request.action.name(),
        "outcome": outcome(&result),
    });
    // An answer is forced past herdr's blocked guard, so it gets its own
    // action name. Only the target and the outcome are stored: the answer
    // text is typed input and never audited, like a prompt.
    let audit_action = if matches!(request.action, AgentAction::Answer { .. }) {
        "agent.answer"
    } else {
        "agent.action"
    };
    record(
        &state,
        audit_action,
        &format!("terminal:{}", request.terminal),
        detail,
    )
    .await;

    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => agents_error_response(&error),
    }
}

/// Starts an agent in a directory.
#[utoipa::path(
    post,
    path = "/api/agents/spawn",
    tag = "agents",
    operation_id = "agents_spawn",
    request_body = SpawnAgentRequest,
    responses(
        (status = 200, description = "The new terminal", body = TerminalInfo),
        (status = 409, description = "The backend refuses the spawn", body = ApiError),
        (status = 422, description = "The command exited immediately", body = ApiError),
        (status = 502, description = "The backend failed", body = ApiError),
        (status = 503, description = "No backend is available", body = ApiError)
    )
)]
pub async fn spawn(
    State(state): State<AppState>,
    Json(request): Json<SpawnAgentRequest>,
) -> Response {
    let result = state.agents.spawn(&request).await;
    // Typed input is never stored: the row names the program, not its
    // arguments, which may carry a prompt.
    let detail = json!({
        "program": program_name(&request.line),
        "cwd": request.cwd,
        "outcome": outcome(&result),
    });
    record(&state, "agent.spawn", "terminal:new", detail).await;

    match result {
        Ok(info) => Json(info).into_response(),
        Err(error) => agents_error_response(&error),
    }
}

/// Reads one agent's visible screen.
///
/// History is never served: herdr-core scrolls a full-screen program to stitch
/// it, and scrolling is input to that program.
#[utoipa::path(
    get,
    path = "/api/agents/{terminal}/screen",
    tag = "agents",
    operation_id = "agents_screen",
    params(
        ("terminal" = String, Path, description = "backend terminal id")
    ),
    responses(
        (status = 200, description = "The screen text", body = ScreenText),
        (status = 404, description = "No such terminal", body = ApiError),
        (status = 502, description = "The backend failed", body = ApiError),
        (status = 503, description = "No backend is available", body = ApiError)
    )
)]
pub async fn screen(State(state): State<AppState>, UrlPath(terminal): UrlPath<String>) -> Response {
    match state.agents.screen(&terminal).await {
        Ok(screen) => Json(screen).into_response(),
        Err(error) => agents_error_response(&error),
    }
}

/// Upgrades a same-origin request to the agent's attach socket.
pub async fn upgrade(
    State(state): State<AppState>,
    Extension(user): Extension<RequestUser>,
    UrlPath(terminal): UrlPath<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !origin_allowed(state.auth.origin(), &headers) {
        return error_response(
            StatusCode::FORBIDDEN,
            "origin_rejected",
            "the WebSocket handshake did not come from the Dandelion origin",
        );
    }
    upgrade
        .max_message_size(ws::MAX_INPUT_BYTES)
        .max_frame_size(ws::MAX_INPUT_BYTES)
        .on_upgrade(move |socket| ws::connection(socket, state, user, terminal))
}

/// Appends one audit row; a failure is logged, never returned to the caller.
async fn record(state: &AppState, action: &str, target: &str, detail: serde_json::Value) {
    let detail = detail.to_string();
    if let Err(error) = state
        .audit
        .record(AuditEntry {
            actor: ACTOR,
            action,
            target,
            detail: Some(&detail),
        })
        .await
    {
        tracing::error!(%error, "audit write failed");
    }
}

/// Longest program name an audit row keeps.
const MAX_PROGRAM_CHARS: usize = 64;

/// The program a spawn line runs: its first shell word after any leading
/// `NAME=value` assignments, which may carry a secret. A line whose quoting
/// does not parse records nothing rather than a fragment of it.
fn program_name(line: &str) -> String {
    let Some(words) = shell_words(line) else {
        return String::new();
    };
    words
        .into_iter()
        .find(|word| !is_assignment(word))
        // An option is not a program, and `--token=…` may be a secret.
        .filter(|word| !word.starts_with('-'))
        .unwrap_or_default()
        .chars()
        .take(MAX_PROGRAM_CHARS)
        .collect()
}

/// A shell `NAME=value` prefix word.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Splits a line into words as POSIX sh would for quotes and backslashes
/// (no expansion); `None` when a quote or a trailing backslash is unclosed.
fn shell_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => words.extend(word.take()),
            '\'' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        inner => current.push(inner),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => current.push(chars.next()?),
                        inner => current.push(inner),
                    }
                }
            }
            '\\' => word.get_or_insert_with(String::new).push(chars.next()?),
            other => word.get_or_insert_with(String::new).push(other),
        }
    }
    words.extend(word);
    Some(words)
}

fn outcome<T>(result: &Result<T, AgentsError>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(error) => error_code_and_status(error).0.to_owned(),
    }
}

fn agents_error_response(error: &AgentsError) -> Response {
    let (code, status) = error_code_and_status(error);
    error_response(status, code, &error.to_string())
}

#[cfg(test)]
mod tests {
    use super::program_name;

    #[test]
    fn the_spawn_row_keeps_only_the_program() {
        assert_eq!(
            program_name("claude-ds --resume abc 'fix the bug'"),
            "claude-ds"
        );
        assert_eq!(program_name("  codex  "), "codex");
        assert_eq!(program_name("API_KEY=secret FOO=1 claude -p hi"), "claude");
        assert_eq!(program_name("API_KEY=secret"), "");
        assert_eq!(program_name(""), "");
        assert_eq!(program_name(&"x".repeat(200)).len(), 64);
    }

    #[test]
    fn a_quoted_assignment_never_leaks_into_the_row() {
        assert_eq!(program_name(r#"API_KEY="abc def" claude"#), "claude");
        assert_eq!(
            program_name("TOKEN='a b c' X=\"y\\\" z\" codex -p x"),
            "codex"
        );
        assert_eq!(program_name(r"KEY=a\ b claude"), "claude");
        assert_eq!(
            program_name(r#"API_KEY="abc def claude"#),
            "",
            "unclosed quote"
        );
        assert_eq!(program_name(r"KEY=abc\"), "", "trailing backslash");
    }

    #[test]
    fn a_word_with_an_equals_sign_that_is_not_an_assignment_is_the_program() {
        assert_eq!(program_name("./run=fast --x"), "./run=fast");
    }

    #[test]
    fn a_leading_option_is_not_recorded() {
        assert_eq!(program_name("--token=abc claude"), "");
        assert_eq!(program_name("KEY=1 -x"), "");
    }
}
