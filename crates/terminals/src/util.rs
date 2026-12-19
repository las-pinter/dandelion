//! Small helpers shared by both backends.

use std::{io, time::Duration};

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

/// How long one non-streaming backend call may take.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Longest protocol line read from a backend. A snapshot of many terminals
/// or a full-screen frame is well under this; a peer that never sends a
/// newline cannot grow the buffer without bound.
pub(crate) const MAX_LINE_BYTES: u64 = 8 * 1024 * 1024;

/// `read_line` capped at [`MAX_LINE_BYTES`]: the line is appended to `line`
/// and its byte count returned (0 at end of stream). A line that reaches the
/// cap without a newline is `InvalidData`.
pub(crate) async fn read_bounded_line<R>(reader: &mut R, line: &mut String) -> io::Result<usize>
where
    R: AsyncBufRead + Unpin,
{
    read_line_capped(reader, line, MAX_LINE_BYTES).await
}

async fn read_line_capped<R>(reader: &mut R, line: &mut String, cap: u64) -> io::Result<usize>
where
    R: AsyncBufRead + Unpin,
{
    let read = reader.take(cap).read_line(line).await?;
    if u64::try_from(read).unwrap_or(u64::MAX) >= cap && !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a backend line exceeded {cap} bytes"),
        ));
    }
    Ok(read)
}

/// Returns the first candidate that is not blank.
pub(crate) fn first_non_empty<const N: usize>(candidates: [&str; N]) -> String {
    candidates
        .into_iter()
        .find(|candidate| !candidate.trim().is_empty())
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::io;

    use tokio::io::BufReader;

    use super::read_line_capped;

    #[tokio::test]
    async fn lines_within_the_cap_read_one_at_a_time() {
        let mut reader = BufReader::new(&b"first\nsecond\n"[..]);
        let mut line = String::new();

        assert_eq!(
            read_line_capped(&mut reader, &mut line, 8)
                .await
                .expect("read"),
            6
        );
        assert_eq!(line, "first\n");
        line.clear();
        assert_eq!(
            read_line_capped(&mut reader, &mut line, 8)
                .await
                .expect("read"),
            7
        );
        assert_eq!(line, "second\n");
        line.clear();
        assert_eq!(
            read_line_capped(&mut reader, &mut line, 8)
                .await
                .expect("read"),
            0
        );
    }

    #[tokio::test]
    async fn a_line_longer_than_the_cap_is_refused() {
        let mut reader = BufReader::new(&b"0123456789\n"[..]);
        let mut line = String::new();

        let error = read_line_capped(&mut reader, &mut line, 8)
            .await
            .expect_err("over the cap");

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn a_final_line_without_a_newline_under_the_cap_is_kept() {
        let mut reader = BufReader::new(&b"tail"[..]);
        let mut line = String::new();

        assert_eq!(
            read_line_capped(&mut reader, &mut line, 8)
                .await
                .expect("read"),
            4
        );
        assert_eq!(line, "tail");
    }
}
