//! MIDI message strings (`midi:<kind>:<channel>[:<number>]`), raw message decoding and encoding.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Any,
    /// Zero-based channel 0..=15 (`ch1` is 0).
    Ch(u8),
}

impl Channel {
    fn parse(text: &str) -> Result<Self, String> {
        if text == "any" {
            return Ok(Self::Any);
        }
        match text.strip_prefix("ch").and_then(|n| n.parse::<u8>().ok()) {
            Some(n @ 1..=16) => Ok(Self::Ch(n - 1)),
            _ => Err(format!("bad channel {text:?}")),
        }
    }

    pub fn overlaps(self, other: Self) -> bool {
        match (self, other) {
            (Self::Ch(a), Self::Ch(b)) => a == b,
            _ => true,
        }
    }

    pub fn matches(self, channel: u8) -> bool {
        self == Self::Any || self == Self::Ch(channel)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysexIn {
    Lit(u8),
    Any,
    Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InKind {
    Note,
    NoteOn,
    NoteOff,
    Cc,
    Cc14,
    PitchBend,
    Aftertouch,
    Program,
    Sysex(Vec<SysexIn>),
}

/// An inbound message pattern (`on`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InMsg {
    pub kind: InKind,
    pub channel: Channel,
    pub number: u8,
}

impl InMsg {
    pub fn parse(text: &str) -> Result<Self, String> {
        let rest = text.strip_prefix("midi:").ok_or("a message starts with midi:")?;
        let (kind, args) = rest.split_once(':').unwrap_or((rest, ""));
        if kind == "sysex" {
            return Ok(Self { kind: InKind::Sysex(parse_sysex_in(args)?), channel: Channel::Any, number: 0 });
        }
        let mut parts = args.split(':');
        let channel = Channel::parse(parts.next().unwrap_or(""))?;
        let kind = match kind {
            "note" => InKind::Note,
            "note-on" => InKind::NoteOn,
            "note-off" => InKind::NoteOff,
            "cc" => InKind::Cc,
            "cc14" => InKind::Cc14,
            "pitch-bend" => InKind::PitchBend,
            "aftertouch" => InKind::Aftertouch,
            "program" => InKind::Program,
            other => return Err(format!("unknown message kind {other:?}")),
        };
        let number = match kind {
            InKind::PitchBend | InKind::Aftertouch => {
                if parts.next().is_some() {
                    return Err(format!("{rest} takes no number"));
                }
                0
            }
            _ => {
                let limit = if kind == InKind::Cc14 { 31 } else { 127 };
                let n = parse_number(parts.next().ok_or("missing number")?)?;
                if n > limit {
                    return Err(format!("midi number 0x{n:02X} out of range 0..{limit}"));
                }
                n
            }
        };
        Ok(Self { kind, channel, number })
    }

    /// True when one raw message could satisfy both patterns.
    pub fn overlaps(&self, other: &Self) -> bool {
        use InKind::*;
        let kinds = match (&self.kind, &other.kind) {
            (Sysex(a), Sysex(b)) => return sysex_overlap(a, b),
            (Sysex(_), _) | (_, Sysex(_)) => false,
            (Note, Note | NoteOn | NoteOff) | (NoteOn | NoteOff, Note) => true,
            (a, b) => a == b,
        };
        let numbered = !matches!(self.kind, PitchBend | Aftertouch);
        kinds && self.channel.overlaps(other.channel) && (!numbered || self.number == other.number)
    }
}

fn parse_number(text: &str) -> Result<u8, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse::<u8>(),
    };
    parsed.map_err(|_| format!("midi number {text:?} out of range 0..127"))
}

fn sysex_bytes(text: &str) -> Result<Vec<&str>, String> {
    let tokens: Vec<&str> = text.split(' ').collect();
    if tokens.first() != Some(&"F0") || tokens.last() != Some(&"F7") || tokens.len() < 2 {
        return Err("sysex starts with F0 and ends with F7".into());
    }
    Ok(tokens)
}

fn data_byte(token: &str) -> Result<u8, String> {
    let ok = token.len() == 2 && token.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b));
    match u8::from_str_radix(token, 16) {
        Ok(b) if ok && b < 0x80 => Ok(b),
        _ => Err(format!("sysex data byte {token:?} must be uppercase hex 00-7F")),
    }
}

fn parse_sysex_in(text: &str) -> Result<Vec<SysexIn>, String> {
    let tokens = sysex_bytes(text)?;
    let mut out = vec![SysexIn::Lit(0xF0)];
    for token in &tokens[1..tokens.len() - 1] {
        out.push(match *token {
            "??" => SysexIn::Any,
            "vv" => SysexIn::Value,
            other => SysexIn::Lit(data_byte(other)?),
        });
    }
    out.push(SysexIn::Lit(0xF7));
    Ok(out)
}

fn sysex_overlap(a: &[SysexIn], b: &[SysexIn]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (SysexIn::Lit(x), SysexIn::Lit(y)) => x == y,
            _ => true,
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysexOut {
    Lit(u8),
    Value,
    Text,
    /// `rr`, `gg`, `bb`: an `rgb` palette colour (1.1).
    Red,
    Green,
    Blue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutKind {
    NoteOn,
    NoteOff,
    Cc,
    PitchBend,
    Sysex(Vec<SysexOut>),
}

/// An outbound message (`to`) with a concrete channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutMsg {
    pub kind: OutKind,
    /// Zero-based channel; unused for sysex.
    pub channel: u8,
    pub number: u8,
}

impl OutMsg {
    pub fn parse(text: &str) -> Result<Self, String> {
        let rest = text.strip_prefix("midi:").ok_or("a message starts with midi:")?;
        let (kind, args) = rest.split_once(':').unwrap_or((rest, ""));
        if kind == "sysex" {
            let tokens = sysex_bytes(args)?;
            let mut out = vec![SysexOut::Lit(0xF0)];
            for token in &tokens[1..tokens.len() - 1] {
                out.push(match *token {
                    "vv" => SysexOut::Value,
                    "tt" => SysexOut::Text,
                    "rr" => SysexOut::Red,
                    "gg" => SysexOut::Green,
                    "bb" => SysexOut::Blue,
                    other => SysexOut::Lit(data_byte(other)?),
                });
            }
            out.push(SysexOut::Lit(0xF7));
            return Ok(Self { kind: OutKind::Sysex(out), channel: 0, number: 0 });
        }
        let mut parts = args.split(':');
        let channel = match Channel::parse(parts.next().unwrap_or(""))? {
            Channel::Ch(c) => c,
            Channel::Any => return Err("an output names one channel".into()),
        };
        let kind = match kind {
            "note-on" => OutKind::NoteOn,
            "note-off" => OutKind::NoteOff,
            "cc" => OutKind::Cc,
            "pitch-bend" => OutKind::PitchBend,
            other => return Err(format!("{other:?} cannot be sent")),
        };
        let number = if kind == OutKind::PitchBend {
            0
        } else {
            let n = parse_number(parts.next().ok_or("missing number")?)?;
            if n > 127 {
                return Err(format!("midi number 0x{n:02X} out of range 0..127"));
            }
            n
        };
        Ok(Self { kind, channel, number })
    }

    /// Number of `vv` and `tt` placeholders.
    pub fn placeholders(&self) -> (usize, usize) {
        match &self.kind {
            OutKind::Sysex(bytes) => (
                bytes.iter().filter(|b| **b == SysexOut::Value).count(),
                bytes.iter().filter(|b| **b == SysexOut::Text).count(),
            ),
            _ => (0, 0),
        }
    }

    /// Number of `rr`, `gg` and `bb` tokens.
    pub fn rgb_tokens(&self) -> [usize; 3] {
        let OutKind::Sysex(bytes) = &self.kind else { return [0; 3] };
        [SysexOut::Red, SysexOut::Green, SysexOut::Blue].map(|t| bytes.iter().filter(|b| **b == t).count())
    }

    /// The same message on another zero-based channel (native blink).
    pub fn on_channel(&self, channel: u8) -> Self {
        Self { channel, ..self.clone() }
    }

    /// Whether the message carries a value byte (`note-on`, `note-off`, `cc`, `pitch-bend`, or a sysex with `vv`).
    pub fn has_value_byte(&self) -> bool {
        !self.is_sysex() || self.placeholders().0 == 1
    }

    pub fn is_sysex(&self) -> bool {
        matches!(self.kind, OutKind::Sysex(_))
    }

    /// Wire bytes for a 7-bit `value` and the ASCII `text` for a `tt` placeholder.
    pub fn encode(&self, value: u8, text: &[u8]) -> Vec<u8> {
        self.encode_with(value, text, [0; 3])
    }

    /// Wire bytes for an `rgb` palette colour in `rr gg bb`.
    pub fn encode_rgb(&self, rgb: [u8; 3]) -> Vec<u8> {
        self.encode_with(0, &[], rgb)
    }

    fn encode_with(&self, value: u8, text: &[u8], rgb: [u8; 3]) -> Vec<u8> {
        let status = |base: u8| base | self.channel;
        match &self.kind {
            OutKind::NoteOn => vec![status(0x90), self.number, value],
            OutKind::NoteOff => vec![status(0x80), self.number, value],
            OutKind::Cc => vec![status(0xB0), self.number, value],
            OutKind::PitchBend => vec![status(0xE0), 0, value],
            OutKind::Sysex(bytes) => {
                let mut out = Vec::with_capacity(bytes.len() + text.len());
                for byte in bytes {
                    match byte {
                        SysexOut::Lit(b) => out.push(*b),
                        SysexOut::Value => out.push(value),
                        SysexOut::Text => out.extend_from_slice(text),
                        SysexOut::Red => out.push(rgb[0]),
                        SysexOut::Green => out.push(rgb[1]),
                        SysexOut::Blue => out.push(rgb[2]),
                    }
                }
                out
            }
        }
    }
}

/// A decoded inbound MIDI message (channel zero-based).
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    NoteOn { ch: u8, n: u8, vel: u8 },
    NoteOff { ch: u8, n: u8, vel: u8 },
    Cc { ch: u8, n: u8, v: u8 },
    /// A completed 14-bit pair on CC `n` (MSB) and `n + 32`; `fine` is false when only the MSB arrived.
    Cc14 { ch: u8, n: u8, v: u16, fine: bool },
    PitchBend { ch: u8, v: u16 },
    Aftertouch { ch: u8, v: u8 },
    Program { ch: u8, n: u8 },
    Sysex(Vec<u8>),
}

impl Msg {
    /// Decodes one complete message; clock, active sensing and other system messages are not bindable.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let status = *bytes.first()?;
        let ch = status & 0x0F;
        let data = |i: usize| bytes.get(i).map(|b| b & 0x7F);
        match status & 0xF0 {
            0x80 => Some(Self::NoteOff { ch, n: data(1)?, vel: data(2)? }),
            0x90 => Some(Self::NoteOn { ch, n: data(1)?, vel: data(2)? }),
            0xB0 => Some(Self::Cc { ch, n: data(1)?, v: data(2)? }),
            0xC0 => Some(Self::Program { ch, n: data(1)? }),
            0xD0 => Some(Self::Aftertouch { ch, v: data(1)? }),
            0xE0 => Some(Self::PitchBend { ch, v: u16::from(data(1)?) | (u16::from(data(2)?) << 7) }),
            0xF0 if status == 0xF0 && bytes.last() == Some(&0xF7) => Some(Self::Sysex(bytes.to_vec())),
            _ => None,
        }
    }
}
