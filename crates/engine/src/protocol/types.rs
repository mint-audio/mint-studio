//! Value types shared by commands and events. Each one rejects values the schemas reject, while deserializing.
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Starts the message of a value that is well formed but outside its range, so that it answers `invalid_value`.
pub(crate) const OUT_OF_RANGE: &str = "out of range: ";

macro_rules! ranged {
    ($(#[$doc:meta])* $name:ident($t:ty), $lo:expr, $hi:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name($t);

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::try_from(<$t>::deserialize(deserializer)?).map_err(D::Error::custom)
            }
        }

        impl TryFrom<$t> for $name {
            type Error = String;
            fn try_from(value: $t) -> Result<Self, String> {
                if ($lo..=$hi).contains(&value) {
                    Ok(Self(value))
                } else {
                    Err(format!("{OUT_OF_RANGE}{} {value} is not in {}..={}", stringify!($name), $lo, $hi))
                }
            }
        }

        impl From<$name> for $t {
            fn from(value: $name) -> $t {
                value.0
            }
        }

        impl $name {
            pub fn get(self) -> $t {
                self.0
            }
        }
    };
}

macro_rules! one_of {
    ($(#[$doc:meta])* $name:ident($t:ty), [$($allowed:expr),+]) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name($t);

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::try_from(<$t>::deserialize(deserializer)?).map_err(D::Error::custom)
            }
        }

        impl TryFrom<$t> for $name {
            type Error = String;
            fn try_from(value: $t) -> Result<Self, String> {
                if [$($allowed),+].contains(&value) {
                    Ok(Self(value))
                } else {
                    Err(format!("{OUT_OF_RANGE}{} {value} is not one of {:?}", stringify!($name), [$($allowed),+]))
                }
            }
        }

        impl From<$name> for $t {
            fn from(value: $name) -> $t {
                value.0
            }
        }

        impl $name {
            pub fn get(self) -> $t {
                self.0
            }
        }
    };
}

ranged!(
    /// A deck, 1 to 4.
    Deck(u8), 1, 4
);
ranged!(Gain(f64), 0.0, 1.5);
ranged!(Unit(f64), 0.0, 1.0);
ranged!(Bipolar(f64), -1.0, 1.0);
ranged!(TempoRatio(f64), 0.5, 2.0);
ranged!(Bpm(f64), 20.0, 400.0);
ranged!(Semitones(f64), -12.0, 12.0);
ranged!(BufferFrames(u32), 32, 4096);
ranged!(RateHz(u32), 1, 120);
ranged!(CueIndex(u8), 1, 16);
ranged!(FxSlot(u8), 1, 4);
ranged!(FxParam(u8), 1, 8);
ranged!(ShiftMs(f64), -1000.0, 1000.0);
ranged!(LoopBeats(f64), 0.0625, 64.0);
ranged!(LoopMoveBeats(f64), -64.0, 64.0);
ranged!(RollBeats(f64), 0.0625, 8.0);
ranged!(RampBeats(f64), 0.25, 512.0);
ranged!(BeatsPerBar(u8), 1, 12);
ranged!(Step(u8), 0, 47);
ranged!(ChannelPair(u8), 0, 31);
ranged!(
    /// A trim in dB (`deck.trim`, `deck.load gain_db`, clip `gain_db`).
    TrimDb(f64), -24.0, 24.0
);
ranged!(
    /// A saved loop slot, 1 to 8.
    SavedIndex(u8), 1, 8
);
ranged!(
    /// A pad-grid row, 1 to 8.
    Row(u8), 1, 8
);
ranged!(
    /// A pad-grid column, 1 to 8.
    Column(u8), 1, 8
);
ranged!(
    /// A master bus effect slot, 1 or 2.
    MasterSlot(u8), 1, 2
);

ranged!(NonNegative(f64), 0.0, f64::MAX);
ranged!(Positive(u64), 1, u64::MAX);
one_of!(Factor(f64), [0.5, 2.0]);
one_of!(
    /// Bars a clip capture takes.
    Bars(u8), [1, 2, 4, 8, 16]
);
one_of!(
    /// The only value of `clip.stop`'s `all`.
    AllRows(bool), [true]
);
one_of!(
    /// `hello.decks`: a 1.2 engine always has four.
    DeckCount(u8), [4]
);
one_of!(
    /// The pad grid's rows and columns: always eight.
    GridSide(u8), [8]
);
one_of!(OutputRate(u32), [44100, 48000, 88200, 96000]);
one_of!(ExportRate(u32), [44100, 48000, 96000]);
one_of!(BitDepth(u8), [16, 24, 32]);

/// Beats of a pad-grid clip: 0.25 to 256 in quarter beats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipBeats(f64);

impl TryFrom<f64> for ClipBeats {
    type Error = String;
    fn try_from(value: f64) -> Result<Self, String> {
        if (0.25..=256.0).contains(&value) && (value * 4.0).fract() == 0.0 {
            Ok(Self(value))
        } else {
            Err(format!("{OUT_OF_RANGE}clip beats {value} are not quarter beats from 0.25 to 256"))
        }
    }
}

impl Serialize for ClipBeats {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ClipBeats {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(f64::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl ClipBeats {
    pub fn get(self) -> f64 {
        self.0
    }
}

/// A `clock.nudge`: −1 to 1 beats, not 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NudgeBeats(f64);

impl TryFrom<f64> for NudgeBeats {
    type Error = String;
    fn try_from(value: f64) -> Result<Self, String> {
        if (-1.0..=1.0).contains(&value) && value != 0.0 {
            Ok(Self(value))
        } else {
            Err(format!("{OUT_OF_RANGE}a nudge of {value} beats is not in -1..=1 without 0"))
        }
    }
}

impl Serialize for NudgeBeats {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for NudgeBeats {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(f64::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl NudgeBeats {
    pub fn get(self) -> f64 {
        self.0
    }
}

macro_rules! text {
    ($(#[$doc:meta])* $name:ident, $what:literal, $valid:expr) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub struct $name(String);

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::try_from(String::deserialize(deserializer)?).map_err(D::Error::custom)
            }
        }

        impl TryFrom<String> for $name {
            type Error = String;
            fn try_from(value: String) -> Result<Self, String> {
                let valid: fn(&str) -> bool = $valid;
                if valid(&value) {
                    Ok(Self(value))
                } else {
                    Err(format!("{OUT_OF_RANGE}{:?} is not {}", value, $what))
                }
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

fn is_id(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_path(text: &str, wildcard: bool) -> bool {
    let mut segments = text.split('.');
    let first = segments.next().unwrap_or("");
    let mut count = 1;
    let plain = |segment: &str| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    let rest = segments.all(|segment| {
        count += 1;
        plain(segment) || (wildcard && segment == "*")
    });
    rest && count >= 2 && first.starts_with(|c: char| c.is_ascii_lowercase()) && plain(first)
}

fn is_model_id(text: &str) -> bool {
    text.len() <= 64 && text.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'.' | b'_' | b'-'))
}

text!(
    /// A name chosen by a client: a subscription or an export.
    Id, "an id of 1 to 64 letters, digits, dots, dashes and underscores", is_id
);
text!(
    /// SHA-256 of the decoded audio, lowercase hex.
    TrackHash, "64 lowercase hex digits", |t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
);
text!(ModelId, "a stem model id", is_model_id);
text!(
    /// A concrete control path, such as `deck.1.stem.drums.gain`.
    ControlPath, "a control path", |t| is_path(t, false)
);
text!(
    /// A control path whose segments may be `*`.
    ControlPattern, "a control path pattern", |t| is_path(t, true)
);
text!(FxUnitId, "an effect unit id", |t| t.len() <= 64 && t.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')));
text!(
    /// Not empty.
    NonEmpty, "empty", |t| !t.is_empty()
);
text!(
    /// A file a `mix` load decodes: wav, flac, mp3, ogg or m4a.
    MixPath, "a wav, flac, mp3, ogg or m4a file", |t| has_extension(t, &["wav", "flac", "mp3", "ogg", "m4a"])
);
text!(
    /// A clip file: wav or flac.
    ClipPath, "a wav or flac file", |t| has_extension(t, &["wav", "flac"])
);
text!(
    /// Where a clip capture writes: a wav file.
    WavPath, "a wav file", |t| has_extension(t, &["wav"])
);

/// Whether a non-empty path ends in `.` and one of the extensions, in any case.
fn has_extension(text: &str, extensions: &[&str]) -> bool {
    text.rsplit_once('.').is_some_and(|(_, ext)| extensions.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)))
}

impl ControlPattern {
    /// Whether a concrete path matches, segment by segment.
    pub fn matches(&self, path: &str) -> bool {
        let (mut want, mut have) = (self.0.split('.'), path.split('.'));
        loop {
            match (want.next(), have.next()) {
                (None, None) => return true,
                (Some(w), Some(h)) if w == "*" || w == h => {}
                _ => return false,
            }
        }
    }
}

/// A field that must be present but may be `null`.
pub(crate) fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    Ui,
    Hardware,
    Automix,
    Plugin,
    Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stem {
    Voice,
    Drums,
    Bass,
    Rest,
}

impl Stem {
    pub const ALL: [Stem; 4] = [Stem::Voice, Stem::Drums, Stem::Bass, Stem::Rest];

    /// The position in the stem order of the stem cache.
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        ["voice", "drums", "bass", "rest"][self.index()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Low,
    Mid,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Host {
    Wasapi,
    Asio,
    Coreaudio,
    Alsa,
    Jack,
    Pipewire,
    Pulse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Exclusive,
    Shared,
    Asio,
}

/// An output mode as `output.configure` asks for it and `output.state` reports it; `none` is the null backend (1.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputMode {
    Exclusive,
    Shared,
    Asio,
    None,
}

impl From<Mode> for OutputMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Exclusive => OutputMode::Exclusive,
            Mode::Shared => OutputMode::Shared,
            Mode::Asio => OutputMode::Asio,
        }
    }
}

/// What a 1.2 engine implements (`hello.features`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Clock,
    PadGrid,
    ClipCapture,
    EditList,
    QuantizedSeek,
    Slip,
    Reverse,
    SavedLoops,
    BeatgridEdit,
    Trim,
    JogBend,
    FxCatalog,
    FxMaster,
    FxRelease,
    OutputNone,
    Gridless,
    MixLoad,
    /// `output.calibrate` and `calibration.result`; no 1.2 engine serves it.
    Calibrate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchMode {
    Loop,
    Retrigger,
    Oneshot,
    Gate,
}

/// Where pad launches and stops land on the master clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quantize {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "beat")]
    Beat,
    #[serde(rename = "bar")]
    Bar,
    #[serde(rename = "2bars")]
    TwoBars,
    #[serde(rename = "4bars")]
    FourBars,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockSource {
    Deck,
    Internal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SampleFormat {
    I16,
    I24,
    I32,
    F32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncMode {
    Off,
    Tempo,
    Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossfaderCurve {
    Smooth,
    Sharp,
    ConstantPower,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Center,
    Right,
}

impl Side {
    /// A deck's crossfader side before anything sets it (`deck` 0-based): decks 1 and 3 left, 2 and 4 right.
    pub fn start(deck: usize) -> Side {
        if deck % 2 == 0 {
            Side::Left
        } else {
            Side::Right
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Center => "center",
            Side::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RampCurve {
    Linear,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadMessage,
    UnsupportedCommand,
    VersionMismatch,
    InvalidValue,
    UnknownControl,
    ControlReadOnly,
    NoSuchDeck,
    DeckEmpty,
    DeckNotReady,
    UnknownSubscription,
    TooManySubscriptions,
    StemsNotReady,
    StemsMetaInvalid,
    DeviceNotFound,
    DeviceBusy,
    ExclusiveUnavailable,
    FormatUnsupported,
    BufferUnsupported,
    QueueFull,
    SchedulerFull,
    RecordFailed,
    ExportFailed,
    IoError,
    Internal,
    PadEmpty,
    PadBusy,
    PadMemory,
}

/// A position that is never negative.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Position {
    Frame(FramePosition),
    Beat(BeatPosition),
    Ms(MsPosition),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FramePosition {
    pub frame: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeatPosition {
    pub beat: NonNegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MsPosition {
    pub ms: NonNegative,
}

/// A position that may be negative, as an offset of a relative seek.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SignedPosition {
    Frame(SignedFrame),
    Beat(SignedBeat),
    Ms(SignedMs),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedFrame {
    pub frame: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedBeat {
    pub beat: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMs {
    pub ms: f64,
}

impl SignedPosition {
    /// The same position when it is not negative, as an absolute seek needs.
    pub fn absolute(self) -> Option<Position> {
        match self {
            SignedPosition::Frame(SignedFrame { frame }) => u64::try_from(frame).ok().map(|frame| Position::Frame(FramePosition { frame })),
            SignedPosition::Beat(SignedBeat { beat }) => NonNegative::try_from(beat).ok().map(|beat| Position::Beat(BeatPosition { beat })),
            SignedPosition::Ms(SignedMs { ms }) => NonNegative::try_from(ms).ok().map(|ms| Position::Ms(MsPosition { ms })),
        }
    }
}

/// Where a command waits for, instead of applying at the next callback.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum At {
    Frame(AtFrame),
    Beat(AtBeat),
    TimelineBeat(AtTimelineBeat),
    Clock(AtClock),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtFrame {
    pub frame: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtBeat {
    pub deck: Deck,
    pub beat: NonNegative,
}

/// 1.2: a beat of the deck's edit-list timeline (the track when it has none).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtTimelineBeat {
    pub deck: Deck,
    pub timeline_beat: NonNegative,
}

/// 1.2: a beat or the start of a bar of the master clock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtClock {
    pub clock: ClockTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClockTime {
    Beat(ClockBeat),
    Bar(ClockBar),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockBeat {
    pub beat: NonNegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockBar {
    pub bar: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    pub major: u32,
    pub minor: u32,
}

/// The protocol major and minor this engine speaks.
pub const PROTOCOL: Protocol = Protocol { major: 1, minor: 2 };

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub device_id: NonEmpty,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_pair: Option<ChannelPair>,
}

/// A number, a flag or a name, as a control carries it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControlValue {
    Bool(bool),
    Number(f64),
    Text(String),
}
