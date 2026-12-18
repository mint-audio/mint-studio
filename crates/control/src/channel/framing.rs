//! Newline framing with a size limit.

use std::io::{self, BufRead, Write};

use super::{Message, MESSAGE_MAX};

/// How reading a frame ended without a message.
#[derive(Debug)]
pub(crate) enum FrameError {
    /// The peer closed the connection.
    Eof,
    /// More than `MESSAGE_MAX` bytes without a newline.
    TooLarge,
    /// No complete message within the read timeout.
    Timeout,
    /// The connection failed.
    Io,
}

/// Reads one newline-terminated frame of at most `MESSAGE_MAX` bytes (the newline and a `\r` before it are
/// stripped).
pub(crate) fn read_frame(reader: &mut impl BufRead) -> Result<Vec<u8>, FrameError> {
    let mut frame = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Err(FrameError::Timeout),
            Err(_) => return Err(FrameError::Io),
        };
        if available.is_empty() {
            return Err(FrameError::Eof);
        }
        let (take, done) = match available.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (available.len(), false),
        };
        frame.extend_from_slice(&available[..take]);
        reader.consume(take);
        let body = if done { frame.len() - 1 } else { frame.len() };
        if body > MESSAGE_MAX {
            return Err(FrameError::TooLarge);
        }
        if done {
            frame.pop();
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            return Ok(frame);
        }
    }
}

pub(crate) fn write_message(writer: &mut impl Write, message: &Message) -> io::Result<()> {
    writer.write_all(&message.to_line())?;
    writer.flush()
}
