//! Newline framing with a size limit.

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Instant;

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
    read_frame_with(reader, |_| Ok(()))
}

/// Like [`read_frame`], but the whole frame must arrive by `deadline`: each read waits only for the time left, so a
/// peer trickling bytes cannot stretch a per-read timeout.
pub(crate) fn read_frame_by(reader: &mut BufReader<TcpStream>, deadline: Instant) -> Result<Vec<u8>, FrameError> {
    read_frame_with(reader, |reader| {
        let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or(FrameError::Timeout)?;
        reader.get_ref().set_read_timeout(Some(left)).map_err(|_| FrameError::Io)
    })
}

/// [`read_frame`] with `before_read` run before each read from `reader`.
fn read_frame_with<R: BufRead>(reader: &mut R, mut before_read: impl FnMut(&mut R) -> Result<(), FrameError>) -> Result<Vec<u8>, FrameError> {
    let mut frame = Vec::new();
    loop {
        before_read(reader)?;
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
