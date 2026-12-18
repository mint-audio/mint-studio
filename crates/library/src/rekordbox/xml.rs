//! Streaming reading and writing of `DJ_PLAYLISTS` XML. The reader never holds more than one
//! element: it refuses DTDs (so no entity is ever expanded), elements over 16 MiB, nesting deeper
//! than 64 and anything that is not a well-formed document with one `DJ_PLAYLISTS` root.

use crate::error::{err, ErrorCode, LibraryError, Result};
use quick_xml::events::Event;
use quick_xml::XmlVersion;
use std::cell::Cell;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::rc::Rc;

const MAX_ELEMENT_BYTES: u64 = 16 << 20;
const MAX_DEPTH: usize = 64;

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    err(ErrorCode::XmlInvalid, message)
}

/// Counts bytes read since the last reset, to bound one element.
struct Counted<R> {
    inner: R,
    since: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.since.set(self.since.get() + n as u64);
        Ok(n)
    }
}

/// An element's attributes, in document order, unescaped.
#[derive(Debug, Clone, Default)]
pub(crate) struct Attrs(Vec<(String, String)>);

impl Attrs {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// A trimmed, non-empty value.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.get(name).map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.text(name).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite())
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.text(name).and_then(|s| s.parse::<i64>().ok())
    }
}

pub(crate) enum Ev {
    /// A start tag, or an empty element (`empty`, no matching `End` follows).
    Start { name: String, attrs: Attrs, empty: bool },
    End,
    Eof,
}

pub(crate) struct XmlReader {
    reader: quick_xml::Reader<BufReader<Counted<File>>>,
    since: Rc<Cell<u64>>,
    buf: Vec<u8>,
    /// Open elements, outermost first.
    pub stack: Vec<String>,
    root_seen: bool,
}

impl XmlReader {
    pub fn open(path: &Path) -> Result<XmlReader> {
        let file = File::open(path).map_err(|e| {
            let code = if e.kind() == std::io::ErrorKind::NotFound { ErrorCode::NotFound } else { ErrorCode::IoFailed };
            LibraryError::new(code, format!("cannot read {}: {e}", path.display()))
        })?;
        let since = Rc::new(Cell::new(0));
        let mut reader = quick_xml::Reader::from_reader(BufReader::with_capacity(64 << 10, Counted { inner: file, since: since.clone() }));
        let config = reader.config_mut();
        config.check_end_names = true;
        config.check_comments = true;
        config.allow_unmatched_ends = false;
        config.expand_empty_elements = false;
        Ok(XmlReader { reader, since, buf: Vec::new(), stack: Vec::new(), root_seen: false })
    }

    /// The name of the element `depth` levels down from the root (0 = root), if open.
    pub fn at(&self, depth: usize) -> Option<&str> {
        self.stack.get(depth).map(String::as_str)
    }

    fn position(&self) -> u64 {
        self.reader.buffer_position()
    }

    fn fail<T>(&self, what: impl std::fmt::Display) -> Result<T> {
        invalid(format!("not a well-formed DJ_PLAYLISTS document at byte {}: {what}", self.position()))
    }

    fn attrs(&self, e: &quick_xml::events::BytesStart) -> Result<Attrs> {
        let mut out = Vec::new();
        for a in e.attributes() {
            let a = match a {
                Ok(a) => a,
                Err(e) => return self.fail(e),
            };
            let key: &str = a.key.as_ref();
            let key = key.to_owned();
            let value = match a.normalized_value(XmlVersion::Implicit1_0) {
                Ok(v) => v.into_owned(),
                Err(e) => return self.fail(e),
            };
            out.push((key, value));
        }
        Ok(Attrs(out))
    }

    fn element(&mut self, e: &quick_xml::events::BytesStart, empty: bool) -> Result<Ev> {
        let qname = e.name();
        let name: String = AsRef::<str>::as_ref(&qname).to_owned();
        if self.stack.is_empty() {
            if self.root_seen {
                return self.fail("a second root element");
            }
            if name != "DJ_PLAYLISTS" {
                return self.fail(format!("the root element is {name}, not DJ_PLAYLISTS"));
            }
            self.root_seen = true;
        }
        let attrs = self.attrs(e)?;
        if !empty {
            if self.stack.len() >= MAX_DEPTH {
                return self.fail("elements nest too deeply");
            }
            self.stack.push(name.clone());
        }
        Ok(Ev::Start { name, attrs, empty })
    }

    pub fn next(&mut self) -> Result<Ev> {
        loop {
            self.buf.clear();
            self.since.set(0);
            let event = self.reader.read_event_into(&mut self.buf);
            if self.since.get() > MAX_ELEMENT_BYTES {
                return invalid(format!("an element at byte {} is larger than 16 MiB", self.position()));
            }
            let event = match event {
                Ok(ev) => ev.into_owned(),
                Err(e) => return self.fail(e),
            };
            match event {
                Event::Decl(d) => {
                    if let Some(enc) = d.encoding() {
                        let enc = enc.map_err(|e| LibraryError::new(ErrorCode::XmlInvalid, format!("XML declaration: {e}")))?;
                        let enc = enc.to_ascii_lowercase();
                        if enc != "utf-8" && enc != "utf8" {
                            return invalid(format!("the file is {enc}; rekordbox XML is UTF-8"));
                        }
                    }
                }
                Event::PI(_) | Event::Comment(_) => {}
                Event::DocType(_) => return invalid("a DTD (<!DOCTYPE …>) is not accepted in rekordbox XML"),
                Event::Text(t) => {
                    if self.stack.is_empty() && t.chars().any(|c| !c.is_whitespace()) {
                        return self.fail("text outside the root element");
                    }
                }
                Event::CData(_) => {
                    if self.stack.is_empty() {
                        return self.fail("CDATA outside the root element");
                    }
                }
                Event::GeneralRef(r) => {
                    let name: &str = r.as_ref();
                    let predefined = matches!(name, "amp" | "lt" | "gt" | "quot" | "apos");
                    if self.stack.is_empty() || !(predefined || r.is_char_ref() && r.resolve_char_ref().ok().flatten().is_some()) {
                        return self.fail(format!("undeclared entity &{};", name));
                    }
                }
                Event::Start(e) => return self.element(&e, false),
                Event::Empty(e) => return self.element(&e, true),
                Event::End(_) => {
                    if self.stack.pop().is_none() {
                        return self.fail("an end tag without a start tag");
                    }
                    return Ok(Ev::End);
                }
                Event::Eof => {
                    if !self.root_seen {
                        return self.fail("no DJ_PLAYLISTS element");
                    }
                    if let Some(open) = self.stack.last() {
                        return self.fail(format!("<{open}> is never closed"));
                    }
                    return Ok(Ev::Eof);
                }
            }
        }
    }

    /// Skips the rest of the element just opened (after a non-empty `Start`).
    pub fn skip(&mut self) -> Result<()> {
        let depth = self.stack.len();
        loop {
            match self.next()? {
                Ev::End if self.stack.len() < depth => return Ok(()),
                Ev::Eof => return self.fail("unexpected end of file"),
                _ => {}
            }
        }
    }
}

/// Escapes an attribute value; characters XML 1.0 cannot carry are dropped.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Writes `<name a="v" …` (the caller closes it).
pub(crate) fn open_tag(out: &mut impl Write, indent: usize, name: &str, attrs: &[(&str, String)]) -> std::io::Result<()> {
    write!(out, "{:indent$}<{name}", "", indent = indent)?;
    for (k, v) in attrs {
        write!(out, " {k}=\"{}\"", escape(v))?;
    }
    Ok(())
}
