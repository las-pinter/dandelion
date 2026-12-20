//! herdr-core framed attach: handshake, frame relay and CREDIT flow control.

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::error::TerminalError;
use crate::frame::{Frame, FrameDecoder, FrameKind};
use crate::jsonrpc::{self, Incoming, Request};
use crate::model::{AttachMode, AttachOptions, TerminalId, TerminalSize};
use crate::stream::{AttachCommand, AttachEvent, AttachSession};
use crate::util::CALL_TIMEOUT;

use super::client::CoreClient;
use super::wire::{AttachParams, AttachResult, Terminal};

/// Channel carrying JSON-RPC control messages.
const CONTROL_CHANNEL: u32 = 0;

/// The terminal size an observer must render at, from the attach reply.
///
/// `None` for a terminal that reported no size, so the client keeps its own.
fn observer_size(terminal: &Terminal) -> Option<TerminalSize> {
    (terminal.cols > 0 && terminal.rows > 0)
        .then(|| TerminalSize::new(terminal.cols, terminal.rows))
}

/// How many output frames may wait for the consumer.
const EVENT_CAPACITY: usize = 128;

/// How many commands may wait for the socket.
const COMMAND_CAPACITY: usize = 32;

/// Opens a framed connection, attaches to a terminal, and returns its session.
pub(crate) async fn attach(
    client: &CoreClient,
    id: &TerminalId,
    options: AttachOptions,
) -> Result<AttachSession, TerminalError> {
    let mut stream = client.connect().await?;

    let hello = Request::new(
        "hello",
        "hello",
        serde_json::json!({
            "generation": crate::detect::CORE_GENERATION,
            "framed": true,
        }),
    );
    stream.write_all(hello.encode_line().as_bytes()).await?;
    stream.flush().await?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let read = timeout(
        CALL_TIMEOUT,
        crate::util::read_bounded_line(&mut reader, &mut line),
    )
    .await
    .map_err(|_| TerminalError::Timeout)??;
    if read == 0 {
        return Err(TerminalError::Protocol(
            "core closed the connection during the framed hello".into(),
        ));
    }
    match jsonrpc::parse_line(&line)? {
        Incoming::Response(response) => {
            let hello = response.into_result()?;
            if hello.get("framed").and_then(Value::as_bool) != Some(true) {
                return Err(TerminalError::Protocol(
                    "core did not switch to framed mode".into(),
                ));
            }
        }
        Incoming::Notification(notification) => {
            return Err(TerminalError::Protocol(format!(
                "unexpected notification {} during the framed hello",
                notification.method
            )));
        }
    }

    let mut stream = reader.into_inner();
    let params = AttachParams {
        terminal: id.as_str().to_owned(),
        cols: options.size.cols,
        rows: options.size.rows,
        observe: options.mode == AttachMode::Observe,
        history: options.history,
        resize_notifications: true,
    };
    let request = Request::new(1_u64, "terminal.attach", serde_json::to_value(params)?);
    let frame = Frame::data(CONTROL_CHANNEL, request.encode_line().into_bytes());
    write_frame(&mut stream, frame).await?;

    let mut decoder = FrameDecoder::new();
    let result = read_attach_reply(&mut stream, &mut decoder, CALL_TIMEOUT).await?;

    let (event_sender, event_receiver) = mpsc::channel(EVENT_CAPACITY);
    // The stream is the terminal's own screen at its own size: the core never
    // resizes a terminal for an observer, so a client only draws cursor
    // addressed output correctly at this size. Announce it before any bytes.
    if let Some(size) = observer_size(&result.terminal) {
        let _ = event_sender.try_send(Ok(AttachEvent::Resized(size)));
    }
    let (command_sender, command_receiver) = mpsc::channel(COMMAND_CAPACITY);
    tokio::spawn(relay(
        stream,
        decoder,
        result.channel,
        event_sender,
        command_receiver,
    ));
    Ok(AttachSession::new(event_receiver, command_sender))
}

/// Waits for the `terminal.attach` reply, within `deadline` overall.
///
/// The deadline covers the whole wait, not each read, so a core that keeps
/// sending frames other than the reply cannot hold the handshake open. Frames
/// buffered after the reply stay in `decoder` for the relay.
async fn read_attach_reply<S>(
    stream: &mut S,
    decoder: &mut FrameDecoder,
    deadline: std::time::Duration,
) -> Result<AttachResult, TerminalError>
where
    S: AsyncRead + Unpin,
{
    let wait = async {
        let mut buffer = [0_u8; 8192];
        loop {
            let read = stream.read(&mut buffer).await?;
            if read == 0 {
                return Err(TerminalError::Protocol(
                    "core closed the connection before answering terminal.attach".into(),
                ));
            }
            decoder.push(&buffer[..read]);
            while let Some(frame) = decoder.next_frame()? {
                if frame.channel != CONTROL_CHANNEL || frame.kind != FrameKind::Data {
                    continue;
                }
                let payload = String::from_utf8(frame.payload)
                    .map_err(|error| TerminalError::Protocol(error.to_string()))?;
                if let Incoming::Response(response) = jsonrpc::parse_line(&payload)? {
                    return Ok(serde_json::from_value(response.into_result()?)?);
                }
            }
        }
    };
    timeout(deadline, wait)
        .await
        .map_err(|_| TerminalError::Timeout)?
}

/// Runs the relay and hands a failure to the consumer as an `Err` event, so the
/// session ends with a reason rather than a bare end of stream.
pub(crate) async fn relay<S>(
    stream: S,
    decoder: FrameDecoder,
    channel: u32,
    events: mpsc::Sender<Result<AttachEvent, TerminalError>>,
    commands: mpsc::Receiver<AttachCommand>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let failures = events.clone();
    if let Err(error) = run_stream(stream, decoder, channel, events, commands).await {
        let _ = failures.send(Err(error)).await;
    }
}

/// Relays frames between the core and the session channels.
///
/// Generic over the stream so a unit test can use a socket pair instead of a
/// real core.
pub(crate) async fn run_stream<S>(
    mut stream: S,
    mut decoder: FrameDecoder,
    channel: u32,
    events: mpsc::Sender<Result<AttachEvent, TerminalError>>,
    mut commands: mpsc::Receiver<AttachCommand>,
) -> Result<(), TerminalError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // The handshake may already have buffered output frames after the attach
    // reply; forward them before waiting for new bytes.
    if drain_frames(&mut stream, &mut decoder, channel, &events).await? {
        return Ok(());
    }
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(AttachCommand::Input(bytes)) => {
                        write_frame(&mut stream, Frame::data(channel, bytes)).await?;
                    }
                    Some(AttachCommand::Resize(size)) => {
                        write_frame(&mut stream, Frame::resize(channel, size)).await?;
                    }
                    Some(AttachCommand::Close) | None => {
                        let _ = write_frame(&mut stream, Frame::close(channel)).await;
                        let _ = events
                            .send(Ok(AttachEvent::Closed { reason: None }))
                            .await;
                        return Ok(());
                    }
                }
            }
            read = stream.read(&mut buffer) => {
                let read = read?;
                if read == 0 {
                    let _ = events
                        .send(Ok(AttachEvent::Closed {
                            reason: Some("core closed the stream".to_owned()),
                        }))
                        .await;
                    return Ok(());
                }
                decoder.push(&buffer[..read]);
                if drain_frames(&mut stream, &mut decoder, channel, &events).await? {
                    return Ok(());
                }
            }
        }
    }
}

/// Forwards every complete buffered frame. Returns true when the relay should
/// stop because the core closed the stream or the consumer went away.
async fn drain_frames<S>(
    stream: &mut S,
    decoder: &mut FrameDecoder,
    channel: u32,
    events: &mpsc::Sender<Result<AttachEvent, TerminalError>>,
) -> Result<bool, TerminalError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    while let Some(frame) = decoder.next_frame()? {
        if frame.channel != channel {
            continue;
        }
        match frame.kind {
            FrameKind::Data => {
                let consumed = u32::try_from(frame.payload.len())
                    .map_err(|_| TerminalError::Protocol("frame too large".into()))?;
                if events
                    .send(Ok(AttachEvent::Data(frame.payload)))
                    .await
                    .is_err()
                {
                    return Ok(true);
                }
                write_frame(stream, Frame::credit(channel, consumed)).await?;
            }
            FrameKind::Resize => {
                if let Some(size) = frame.resize_size()
                    && events.send(Ok(AttachEvent::Resized(size))).await.is_err()
                {
                    return Ok(true);
                }
            }
            FrameKind::Close => {
                let _ = events.send(Ok(AttachEvent::Closed { reason: None })).await;
                return Ok(true);
            }
            _ => {}
        }
    }
    Ok(false)
}

async fn write_frame<S>(stream: &mut S, frame: Frame) -> Result<(), TerminalError>
where
    S: AsyncWrite + Unpin,
{
    let bytes = frame
        .encode()
        .map_err(|error| TerminalError::Protocol(error.to_string()))?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
