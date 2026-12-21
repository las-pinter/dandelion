use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::super::wire::Terminal;
use super::{observer_size, read_attach_reply, relay, run_stream};
use crate::frame::{Frame, FrameDecoder, FrameKind};
use crate::model::TerminalSize;
use crate::stream::{AttachCommand, AttachEvent};

#[test]
fn an_observer_learns_the_terminal_size() {
    use serde_json::json;

    let terminal: Terminal =
        serde_json::from_value(json!({"address": "t7", "cols": 158, "rows": 73}))
            .expect("terminal");
    assert_eq!(observer_size(&terminal), Some(TerminalSize::new(158, 73)));

    let silent: Terminal = serde_json::from_value(json!({"address": "t7"})).expect("terminal");
    assert_eq!(observer_size(&silent), None);
}

async fn read_frame(stream: &mut UnixStream) -> Frame {
    let mut header = [0_u8; 9];
    stream.read_exact(&mut header).await.expect("header");
    let length = u32::from_le_bytes([header[5], header[6], header[7], header[8]]) as usize;
    let mut payload = vec![0_u8; length];
    stream.read_exact(&mut payload).await.expect("payload");
    Frame {
        channel: u32::from_le_bytes([header[0], header[1], header[2], header[3]]),
        kind: FrameKind::from_byte(header[4]),
        payload,
    }
}

async fn write_frame(stream: &mut UnixStream, frame: Frame) {
    stream
        .write_all(&frame.encode().expect("encode"))
        .await
        .expect("write");
}

#[tokio::test]
async fn data_is_forwarded_and_credited() {
    let (client, mut core) = UnixStream::pair().expect("pair");
    let (events, mut received) = mpsc::channel(8);
    let (commands, command_receiver) = mpsc::channel(8);
    let task = tokio::spawn(run_stream(
        client,
        FrameDecoder::new(),
        7,
        events,
        command_receiver,
    ));

    write_frame(&mut core, Frame::data(7, b"hello".to_vec())).await;
    let event = timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("timeout")
        .expect("event");
    assert_eq!(event.expect("ok"), AttachEvent::Data(b"hello".to_vec()));

    let credit = timeout(Duration::from_secs(2), read_frame(&mut core))
        .await
        .expect("credit timeout");
    assert_eq!(credit.kind, FrameKind::Credit);
    assert_eq!(credit.credit_bytes(), Some(5));

    drop(commands);
    assert!(
        timeout(Duration::from_secs(2), task)
            .await
            .expect("task")
            .is_ok()
    );
}

#[tokio::test]
async fn frames_buffered_by_the_handshake_are_delivered_first() {
    let (client, mut core) = UnixStream::pair().expect("pair");
    let mut decoder = FrameDecoder::new();
    decoder.push(&Frame::data(5, b"early".to_vec()).encode().expect("encode"));
    let (events, mut received) = mpsc::channel(8);
    let (commands, command_receiver) = mpsc::channel(8);
    let task = tokio::spawn(run_stream(client, decoder, 5, events, command_receiver));

    let event = timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("timeout")
        .expect("event")
        .expect("ok");
    assert_eq!(event, AttachEvent::Data(b"early".to_vec()));

    let credit = timeout(Duration::from_secs(2), read_frame(&mut core))
        .await
        .expect("credit timeout");
    assert_eq!(credit.credit_bytes(), Some(5));

    drop(commands);
    assert!(
        timeout(Duration::from_secs(2), task)
            .await
            .expect("task")
            .is_ok()
    );
}

#[tokio::test]
async fn resize_and_close_are_reported_and_input_is_forwarded() {
    let (client, mut core) = UnixStream::pair().expect("pair");
    let (events, mut received) = mpsc::channel(8);
    let (commands, command_receiver) = mpsc::channel(8);
    let task = tokio::spawn(run_stream(
        client,
        FrameDecoder::new(),
        3,
        events,
        command_receiver,
    ));

    write_frame(&mut core, Frame::resize(3, TerminalSize::new(100, 30))).await;
    let event = timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("timeout")
        .expect("event")
        .expect("ok");
    assert_eq!(event, AttachEvent::Resized(TerminalSize::new(100, 30)));

    commands
        .send(AttachCommand::Input(b"typed".to_vec()))
        .await
        .expect("send input");
    let input = timeout(Duration::from_secs(2), read_frame(&mut core))
        .await
        .expect("input timeout");
    assert_eq!(input.channel, 3);
    assert_eq!(input.kind, FrameKind::Data);
    assert_eq!(input.payload, b"typed");

    write_frame(&mut core, Frame::close(3)).await;
    let event = timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("timeout")
        .expect("event")
        .expect("ok");
    assert_eq!(event, AttachEvent::Closed { reason: None });
    assert!(
        timeout(Duration::from_secs(2), task)
            .await
            .expect("task")
            .is_ok()
    );
}

#[tokio::test]
async fn a_relay_failure_reaches_the_consumer() {
    let (client, mut core) = UnixStream::pair().expect("pair");
    let (events, mut received) = mpsc::channel(8);
    let (_commands, command_receiver) = mpsc::channel(8);
    tokio::spawn(relay(
        client,
        FrameDecoder::new(),
        7,
        events,
        command_receiver,
    ));

    // A header announcing a payload over the 16 MiB limit.
    let mut header = Frame::data(7, Vec::new()).encode().expect("encode");
    header[5..9].copy_from_slice(&(crate::frame::MAX_PAYLOAD + 1).to_le_bytes());
    core.write_all(&header).await.expect("write");

    let event = timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("timeout")
        .expect("the failure is delivered before the stream ends");
    assert!(event.is_err(), "{event:?}");
}

#[tokio::test]
async fn the_attach_reply_has_one_deadline_however_busy_the_core_is() {
    let (mut client, mut core) = UnixStream::pair().expect("pair");
    // Frames that are never the reply, faster than the deadline.
    let chatter = tokio::spawn(async move {
        loop {
            if core
                .write_all(&Frame::data(9, b"noise".to_vec()).encode().expect("encode"))
                .await
                .is_err()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });

    let mut decoder = FrameDecoder::new();
    let outcome = timeout(
        Duration::from_secs(2),
        read_attach_reply(&mut client, &mut decoder, Duration::from_millis(100)),
    )
    .await
    .expect("the deadline ends the wait");

    assert!(
        matches!(outcome, Err(crate::error::TerminalError::Timeout)),
        "{outcome:?}"
    );
    chatter.abort();
}
