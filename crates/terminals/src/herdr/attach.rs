//! Classic herdr attach through the documented CLI bridge.
//!
//! `herdr terminal session observe|control` prints NDJSON frames on stdout and
//! reads NDJSON commands on stdin. Observe never types or resizes.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;

use crate::error::TerminalError;
use crate::model::{AttachMode, AttachOptions, TerminalId};
use crate::stream::{AttachCommand, AttachEvent, AttachSession};

use super::wire::ControlCommand;

const EVENT_CAPACITY: usize = 128;
const COMMAND_CAPACITY: usize = 32;

/// Spawns the bridge and returns its session.
pub(crate) fn attach(
    binary: &Path,
    id: &TerminalId,
    options: AttachOptions,
) -> Result<AttachSession, TerminalError> {
    let mode = match options.mode {
        AttachMode::Observe => "observe",
        AttachMode::Control => "control",
    };
    let target = checked_target(id)?;
    let mut command = Command::new(binary);
    command
        .arg("terminal")
        .arg("session")
        .arg(mode)
        .arg("--cols")
        .arg(options.size.cols.to_string())
        .arg("--rows")
        .arg(options.size.rows.to_string())
        // The id comes from a URL; after `--` it can only be the target.
        .arg("--")
        .arg(target)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|error| {
        TerminalError::Unavailable(format!("failed to start {}: {error}", binary.display()))
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| TerminalError::Protocol("bridge has no stdout".into()))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| TerminalError::Protocol("bridge has no stdin".into()))?;

    let (event_sender, event_receiver) = mpsc::channel(EVENT_CAPACITY);
    let (command_sender, command_receiver) = mpsc::channel(COMMAND_CAPACITY);
    tokio::spawn(read_frames(BufReader::new(stdout), child, event_sender));
    tokio::spawn(write_commands(
        stdin,
        command_receiver,
        options.mode == AttachMode::Control,
    ));
    Ok(AttachSession::new(event_receiver, command_sender))
}

/// Longest terminal id passed to the bridge.
const MAX_TARGET_LEN: usize = 128;

/// The id as a bridge argument, or `NotFound` when no herdr terminal could
/// have it: herdr ids are short ASCII such as `w1:p1`. A leading `-` is
/// refused as well, so the id can never read as an option.
fn checked_target(id: &TerminalId) -> Result<&str, TerminalError> {
    let raw = id.as_str();
    let well_formed = !raw.is_empty()
        && raw.len() <= MAX_TARGET_LEN
        && !raw.starts_with('-')
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'.' | b'-'));
    if well_formed {
        Ok(raw)
    } else {
        Err(TerminalError::NotFound(format!(
            "{} is not a herdr terminal id",
            raw.escape_debug().take(MAX_TARGET_LEN).collect::<String>()
        )))
    }
}

async fn read_frames(
    mut reader: BufReader<ChildStdout>,
    mut child: Child,
    sender: mpsc::Sender<Result<AttachEvent, TerminalError>>,
) {
    let mut closed = false;
    let mut buffer = String::new();
    loop {
        buffer.clear();
        match crate::util::read_bounded_line(&mut reader, &mut buffer).await {
            Ok(0) => break,
            Ok(_) => match parse_stream_line(buffer.trim_end_matches(['\n', '\r'])) {
                Ok(Some(AttachEvent::Data(bytes))) => {
                    if sender.send(Ok(AttachEvent::Data(bytes))).await.is_err() {
                        break;
                    }
                }
                Ok(Some(AttachEvent::Closed { reason })) => {
                    let _ = sender.send(Ok(AttachEvent::Closed { reason })).await;
                    closed = true;
                    break;
                }
                Ok(Some(event)) => {
                    if sender.send(Ok(event)).await.is_err() {
                        break;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = sender.send(Err(error)).await;
                    break;
                }
            },
            Err(error) => {
                let _ = sender.send(Err(TerminalError::Io(error))).await;
                break;
            }
        }
    }
    // Nobody reads the bridge's stdout any more: a bridge still writing would
    // block on a full pipe and the wait would never return. This holds after a
    // normal `terminal.closed` too: the session is over either way. A bridge
    // that has already exited ignores the signal.
    let _ = child.start_kill();
    let _ = child.wait().await;
    if !closed {
        let _ = sender.send(Ok(AttachEvent::Closed { reason: None })).await;
    }
}

async fn write_commands(
    mut stdin: ChildStdin,
    mut commands: mpsc::Receiver<AttachCommand>,
    allow_control: bool,
) {
    while let Some(command) = commands.recv().await {
        let encoded = match command {
            AttachCommand::Input(bytes) if allow_control => match String::from_utf8(bytes) {
                Ok(text) => serde_json::to_string(&ControlCommand::Input { text: &text }),
                Err(error) => serde_json::to_string(&ControlCommand::InputBytes {
                    bytes: STANDARD.encode(error.into_bytes()),
                }),
            },
            AttachCommand::Resize(size) if allow_control => {
                serde_json::to_string(&ControlCommand::Resize {
                    cols: size.cols,
                    rows: size.rows,
                })
            }
            AttachCommand::Close => break,
            AttachCommand::Input(_) | AttachCommand::Resize(_) => continue,
        };
        let Ok(mut encoded) = encoded else {
            break;
        };
        encoded.push('\n');
        if stdin.write_all(encoded.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            break;
        }
    }
}

/// Parses one NDJSON line from the bridge.
///
/// # Errors
///
/// Returns [`TerminalError::Protocol`] for a frame whose base64 payload is
/// invalid.
pub(crate) fn parse_stream_line(line: &str) -> Result<Option<AttachEvent>, TerminalError> {
    let value: Value = serde_json::from_str(line)?;
    match value.get("type").and_then(Value::as_str) {
        Some("terminal.frame") => {
            let encoded = value
                .get("bytes")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let bytes = STANDARD.decode(encoded).map_err(|error| {
                TerminalError::Protocol(format!("invalid base64 frame: {error}"))
            })?;
            Ok(Some(AttachEvent::Data(bytes)))
        }
        Some("terminal.closed") => Ok(Some(AttachEvent::Closed {
            reason: value
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })),
        _ => Ok(None),
    }
}

/// Resolves the classic herdr binary.
#[must_use]
pub fn default_binary() -> PathBuf {
    PathBuf::from("herdr")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{attach, checked_target, parse_stream_line};
    use crate::error::TerminalError;
    use crate::model::{AttachOptions, TerminalId};
    use crate::stream::AttachEvent;

    #[test]
    fn herdr_style_ids_pass_the_target_check() {
        for id in ["w1:p1", "t7", "ws_2.pane-3"] {
            assert_eq!(checked_target(&TerminalId::new(id)).expect(id), id);
        }
    }

    #[test]
    fn ids_that_could_read_as_options_or_text_are_refused() {
        let long = "a".repeat(129);
        for id in [
            "",
            "-x",
            "--help",
            "w1 p1",
            "w1;rm",
            "w1/p1",
            "wé",
            long.as_str(),
        ] {
            assert!(
                matches!(
                    checked_target(&TerminalId::new(id)),
                    Err(TerminalError::NotFound(_))
                ),
                "{id:.20} must be refused"
            );
        }
    }

    #[test]
    fn a_refused_id_never_starts_the_bridge() {
        // A missing binary would fail as Unavailable; NotFound proves the id
        // was refused before any spawn.
        let result = attach(
            Path::new("/nonexistent/herdr"),
            &TerminalId::new("--help"),
            AttachOptions::default(),
        );

        assert!(matches!(result, Err(TerminalError::NotFound(_))));
    }

    #[test]
    fn frames_decode_their_base64_bytes() {
        let line = r#"{"type":"terminal.frame","seq":1,"full":true,"width":80,"height":24,"encoding":"ansi","bytes":"aGVsbG8="}"#;
        let event = parse_stream_line(line).expect("frame").expect("event");
        assert_eq!(event, AttachEvent::Data(b"hello".to_vec()));
    }

    #[test]
    fn closed_frames_carry_their_reason() {
        let line = r#"{"type":"terminal.closed","reason":"detached"}"#;
        let event = parse_stream_line(line).expect("frame").expect("event");
        assert_eq!(
            event,
            AttachEvent::Closed {
                reason: Some("detached".to_owned())
            }
        );
    }

    #[test]
    fn unknown_frames_and_bad_base64_are_handled() {
        assert_eq!(
            parse_stream_line(r#"{"type":"terminal.scroll","lines":3}"#).expect("other"),
            None
        );
        assert!(parse_stream_line(r#"{"type":"terminal.frame","bytes":"***"}"#).is_err());
    }
}

#[cfg(test)]
mod bridge_tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use tokio::time::timeout;

    use super::attach;
    use crate::model::{AttachOptions, TerminalId};
    use crate::stream::AttachEvent;

    const FRAMES_THEN_CLOSE: &str = "#!/bin/sh\n\
         printf '%s\\n' '{\"type\":\"terminal.frame\",\"seq\":1,\"full\":true,\"width\":80,\"height\":24,\"encoding\":\"ansi\",\"bytes\":\"aGVsbG8=\"}'\n\
         printf '%s\\n' '{\"type\":\"terminal.closed\",\"reason\":\"detached\"}'\n";

    /// A bad frame, then output that never stops.
    const BAD_FRAME_THEN_FLOOD: &str = "#!/bin/sh\n\
         printf '%s\\n' '{\"type\":\"terminal.frame\",\"bytes\":\"***\"}'\n\
         exec yes\n";

    fn fake_binary(tag: &str, script: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dandelion-terminals-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let binary = dir.join("fake-herdr");
        std::fs::write(&binary, script).expect("script");
        let mut permissions = std::fs::metadata(&binary).expect("meta").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&binary, permissions).expect("chmod");
        binary
    }

    #[tokio::test]
    async fn bridge_frames_reach_the_session_in_order() {
        let binary = fake_binary("classic-attach", FRAMES_THEN_CLOSE);
        let session =
            attach(&binary, &TerminalId::new("w1:p1"), AttachOptions::default()).expect("attach");
        let mut session = session;

        let first = timeout(Duration::from_secs(2), session.next_event())
            .await
            .expect("timeout")
            .expect("stream")
            .expect("event");
        assert_eq!(first, AttachEvent::Data(b"hello".to_vec()));

        let second = timeout(Duration::from_secs(2), session.next_event())
            .await
            .expect("timeout")
            .expect("stream")
            .expect("event");
        assert_eq!(
            second,
            AttachEvent::Closed {
                reason: Some("detached".to_owned())
            }
        );

        let _ = std::fs::remove_dir_all(binary.parent().expect("parent"));
    }

    #[tokio::test]
    async fn a_bridge_that_keeps_writing_after_a_bad_frame_still_closes() {
        let binary = fake_binary("classic-flood", BAD_FRAME_THEN_FLOOD);
        let mut session =
            attach(&binary, &TerminalId::new("w1:p1"), AttachOptions::default()).expect("attach");

        let error = timeout(Duration::from_secs(2), session.next_event())
            .await
            .expect("timeout")
            .expect("stream");
        assert!(error.is_err(), "a bad frame is reported: {error:?}");

        let last = timeout(Duration::from_secs(5), session.next_event())
            .await
            .expect("the bridge was stopped instead of blocking forever")
            .expect("stream")
            .expect("event");
        assert_eq!(last, AttachEvent::Closed { reason: None });

        let _ = std::fs::remove_dir_all(binary.parent().expect("parent"));
    }
}
