//! The control catalog: every addressable path of `docs/engine-protocol.md`, what it accepts and the typed command a write
//! turns into. A test holds it against the shipped catalog fixture, so the two cannot drift apart.
use crate::protocol::*;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Bool,
    Float,
    Enum,
    Trigger,
    Relative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Rw,
    Ro,
    Wo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Play,
    Cue,
    CueSet,
    SeekBeats,
    Jog,
    JogSearch,
    JogTouch,
    Tempo,
    Keylock,
    Pitch,
    Sync,
    SyncLocked,
    BeatgridShift,
    BeatgridTap,
    BeatgridSetDownbeat,
    LoopActive,
    LoopBeats,
    LoopHalve,
    LoopDouble,
    LoopMove,
    HotcueTrigger,
    HotcueSet,
    HotcueClear,
    HotcueActive,
    StemGain,
    StemKill,
    StemSolo,
    StemLevel,
    FxOn,
    FxMix,
    FxParam,
    Eq,
    EqKill,
    Filter,
    Gain,
    Fader,
    Xfade,
    Pfl,
    Loaded,
    Ready,
    Bpm,
    Position,
    BeatPhase,
    Level,
    Crossfader,
    CrossfaderCurve,
    MasterGain,
    CueGain,
    CueMix,
    MasterLevel,
    CueLevel,
    RecordActive,
}

pub struct Meta {
    pub ty: Ty,
    pub access: Access,
    pub range: Option<(f64, f64)>,
    pub values: &'static [&'static str],
}

const fn meta(ty: Ty, access: Access, range: Option<(f64, f64)>, values: &'static [&'static str]) -> Meta {
    Meta { ty, access, range, values }
}

impl Kind {
    pub fn meta(self) -> Meta {
        use Access::*;
        use Kind::*;
        use Ty as T;
        let gain = Some((0.0, 1.5));
        let unit = Some((0.0, 1.0));
        let meter = Some((0.0, 4.0));
        match self {
            Play | Cue | Keylock | LoopActive | StemKill | StemSolo | FxOn | EqKill | Pfl | RecordActive => meta(T::Bool, Rw, None, &[]),
            CueSet | LoopHalve | LoopDouble | BeatgridTap | BeatgridSetDownbeat | HotcueSet | HotcueClear => meta(T::Trigger, Wo, None, &[]),
            SeekBeats | Jog | JogSearch | BeatgridShift | LoopMove => meta(T::Relative, Wo, None, &[]),
            JogTouch | HotcueTrigger => meta(T::Bool, Wo, None, &[]),
            Tempo => meta(T::Float, Rw, Some((0.5, 2.0)), &[]),
            Pitch => meta(T::Float, Rw, Some((-12.0, 12.0)), &[]),
            Sync => meta(T::Enum, Rw, None, &["off", "tempo", "phase"]),
            SyncLocked | HotcueActive | Loaded | Ready => meta(T::Bool, Ro, None, &[]),
            LoopBeats => meta(T::Float, Rw, Some((0.0, 64.0)), &[]),
            StemGain | Eq | Gain | MasterGain | CueGain => meta(T::Float, Rw, gain, &[]),
            StemLevel | Level | MasterLevel | CueLevel => meta(T::Float, Ro, meter, &[]),
            FxMix | FxParam | Fader | CueMix => meta(T::Float, Rw, unit, &[]),
            Filter | Crossfader => meta(T::Float, Rw, Some((-1.0, 1.0)), &[]),
            Xfade => meta(T::Enum, Rw, None, &["left", "center", "right"]),
            Bpm => meta(T::Float, Ro, Some((20.0, 400.0)), &[]),
            Position | BeatPhase => meta(T::Float, Ro, unit, &[]),
            CrossfaderCurve => meta(T::Enum, Rw, None, &["smooth", "sharp", "constant_power", "cut"]),
        }
    }
}

const TEMPLATES: &[(&str, Kind)] = &[
    ("deck.{deck}.play", Kind::Play),
    ("deck.{deck}.cue", Kind::Cue),
    ("deck.{deck}.cue.set", Kind::CueSet),
    ("deck.{deck}.seek.beats", Kind::SeekBeats),
    ("deck.{deck}.jog", Kind::Jog),
    ("deck.{deck}.jog.search", Kind::JogSearch),
    ("deck.{deck}.jog.touch", Kind::JogTouch),
    ("deck.{deck}.tempo", Kind::Tempo),
    ("deck.{deck}.keylock", Kind::Keylock),
    ("deck.{deck}.pitch", Kind::Pitch),
    ("deck.{deck}.sync", Kind::Sync),
    ("deck.{deck}.sync.locked", Kind::SyncLocked),
    ("deck.{deck}.beatgrid.shift", Kind::BeatgridShift),
    ("deck.{deck}.beatgrid.tap", Kind::BeatgridTap),
    ("deck.{deck}.beatgrid.set_downbeat", Kind::BeatgridSetDownbeat),
    ("deck.{deck}.loop.active", Kind::LoopActive),
    ("deck.{deck}.loop.beats", Kind::LoopBeats),
    ("deck.{deck}.loop.halve", Kind::LoopHalve),
    ("deck.{deck}.loop.double", Kind::LoopDouble),
    ("deck.{deck}.loop.move", Kind::LoopMove),
    ("deck.{deck}.hotcue.{index}.trigger", Kind::HotcueTrigger),
    ("deck.{deck}.hotcue.{index}.set", Kind::HotcueSet),
    ("deck.{deck}.hotcue.{index}.clear", Kind::HotcueClear),
    ("deck.{deck}.hotcue.{index}.active", Kind::HotcueActive),
    ("deck.{deck}.stem.{stem}.gain", Kind::StemGain),
    ("deck.{deck}.stem.{stem}.kill", Kind::StemKill),
    ("deck.{deck}.stem.{stem}.solo", Kind::StemSolo),
    ("deck.{deck}.stem.{stem}.level", Kind::StemLevel),
    ("deck.{deck}.fx.{slot}.on", Kind::FxOn),
    ("deck.{deck}.fx.{slot}.mix", Kind::FxMix),
    ("deck.{deck}.fx.{slot}.param.{param}", Kind::FxParam),
    ("deck.{deck}.eq.{band}", Kind::Eq),
    ("deck.{deck}.eq.{band}.kill", Kind::EqKill),
    ("deck.{deck}.filter", Kind::Filter),
    ("deck.{deck}.gain", Kind::Gain),
    ("deck.{deck}.fader", Kind::Fader),
    ("deck.{deck}.xfade", Kind::Xfade),
    ("deck.{deck}.pfl", Kind::Pfl),
    ("deck.{deck}.loaded", Kind::Loaded),
    ("deck.{deck}.ready", Kind::Ready),
    ("deck.{deck}.bpm", Kind::Bpm),
    ("deck.{deck}.position", Kind::Position),
    ("deck.{deck}.beat.phase", Kind::BeatPhase),
    ("deck.{deck}.level", Kind::Level),
    ("mixer.crossfader", Kind::Crossfader),
    ("mixer.crossfader.curve", Kind::CrossfaderCurve),
    ("mixer.master.gain", Kind::MasterGain),
    ("mixer.cue.gain", Kind::CueGain),
    ("mixer.cue.mix", Kind::CueMix),
    ("mixer.master.level", Kind::MasterLevel),
    ("mixer.cue.level", Kind::CueLevel),
    ("record.active", Kind::RecordActive),
];

const BANDS: [Band; 3] = [Band::Low, Band::Mid, Band::High];

/// One concrete path, with the indices its placeholders were expanded to (all from zero).
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub kind: Kind,
    pub deck: usize,
    /// The stem, band, slot or hot cue index.
    pub a: usize,
    /// The effect parameter.
    pub b: usize,
}

fn options(placeholder: &str) -> Vec<(String, usize)> {
    match placeholder {
        "deck" => (0..4).map(|i| ((i + 1).to_string(), i)).collect(),
        "stem" => Stem::ALL.iter().map(|stem| (stem.name().to_owned(), stem.index())).collect(),
        "band" => ["low", "mid", "high"].iter().enumerate().map(|(i, name)| ((*name).to_owned(), i)).collect(),
        "slot" => (0..4).map(|i| ((i + 1).to_string(), i)).collect(),
        "param" => (0..8).map(|i| ((i + 1).to_string(), i)).collect(),
        _ => (0..16).map(|i| ((i + 1).to_string(), i)).collect(),
    }
}

/// Every concrete control.
pub fn catalog() -> Vec<Entry> {
    let mut entries = Vec::new();
    for (template, kind) in TEMPLATES {
        let mut partial = vec![Entry { path: String::new(), kind: *kind, deck: 0, a: 0, b: 0 }];
        for (at, segment) in template.split('.').enumerate() {
            let choices = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')).map(|name| (name, options(name)));
            partial = partial
                .into_iter()
                .flat_map(|entry| match &choices {
                    None => vec![Entry { path: if at == 0 { segment.to_owned() } else { format!("{}.{segment}", entry.path) }, ..entry }],
                    Some((name, choices)) => choices
                        .iter()
                        .map(|(text, index)| {
                            let mut next = Entry { path: if at == 0 { text.clone() } else { format!("{}.{text}", entry.path) }, ..entry.clone() };
                            match *name {
                                "deck" => next.deck = *index,
                                "param" => next.b = *index,
                                _ => next.a = *index,
                            }
                            next
                        })
                        .collect(),
                })
                .collect();
        }
        entries.extend(partial);
    }
    entries
}

/// Every concrete control, and where each path is.
pub struct Index {
    pub entries: Vec<Entry>,
    pub by_path: HashMap<String, usize>,
}

pub fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let entries = catalog();
        let by_path = entries.iter().enumerate().map(|(at, entry)| (entry.path.clone(), at)).collect();
        Index { entries, by_path }
    })
}

/// What a writable mixer control reads before anything has set it.
pub fn default(kind: Kind) -> ControlValue {
    use Kind::*;
    match kind {
        StemGain | Eq | Gain | MasterGain | CueGain => ControlValue::Number(1.0),
        FxParam | CueMix => ControlValue::Number(0.5),
        Fader => ControlValue::Number(1.0),
        Xfade => ControlValue::Text("center".into()),
        CrossfaderCurve => ControlValue::Text("constant_power".into()),
        StemKill | StemSolo | FxOn | EqKill | Pfl => ControlValue::Bool(false),
        _ => ControlValue::Number(0.0),
    }
}

pub type Rejected = (ErrorCode, String);

fn invalid(message: impl Into<String>) -> Rejected {
    (ErrorCode::InvalidValue, message.into())
}

fn number(value: &ControlValue) -> Result<f64, Rejected> {
    match value {
        ControlValue::Number(n) if n.is_finite() => Ok(*n),
        _ => Err(invalid("a number is expected")),
    }
}

fn flag(value: &ControlValue) -> Result<bool, Rejected> {
    match value {
        ControlValue::Bool(on) => Ok(*on),
        _ => Err(invalid("true or false is expected")),
    }
}

fn ranged<T: TryFrom<f64, Error = String>>(value: &ControlValue) -> Result<T, Rejected> {
    T::try_from(number(value)?).map_err(invalid)
}

fn name<T: serde::de::DeserializeOwned>(value: &ControlValue) -> Result<T, Rejected> {
    match value {
        ControlValue::Text(text) => serde_json::from_value(serde_json::Value::String(text.clone())).map_err(|_| invalid(format!("{text:?} is not one of the values of this control"))),
        _ => Err(invalid("a name is expected")),
    }
}

impl Entry {
    /// The typed command a write of `value` stands for; the value is checked against the control's type and range.
    pub fn command(&self, value: &ControlValue) -> Result<CommandBody, Rejected> {
        let meta = self.kind.meta();
        if meta.access == Access::Ro {
            return Err((ErrorCode::ControlReadOnly, format!("{} is read-only", self.path)));
        }
        if let Some((lo, hi)) = meta.range {
            if !(lo..=hi).contains(&number(value)?) {
                return Err(invalid(format!("{} accepts {lo} to {hi}", self.path)));
            }
        }
        if meta.ty == Ty::Enum && !matches!(value, ControlValue::Text(text) if meta.values.contains(&text.as_str())) {
            return Err(invalid(format!("{} accepts one of {}", self.path, meta.values.join(", "))));
        }
        let deck = Deck::try_from(self.deck as u8 + 1).map_err(invalid)?;
        let stem = Stem::ALL[self.a.min(3)];
        let band = BANDS[self.a.min(2)];
        let slot = FxSlot::try_from(self.a as u8 + 1).map_err(invalid);
        let trigger = |value: &ControlValue| match flag(value) {
            Ok(true) => Ok(()),
            _ => Err(invalid("a trigger is written with true")),
        };
        Ok(match self.kind {
            Kind::Play => {
                if flag(value)? {
                    CommandBody::DeckPlay { deck }
                } else {
                    CommandBody::DeckPause { deck }
                }
            }
            Kind::Cue => CommandBody::DeckCue { deck, action: if flag(value)? { CueAction::Press } else { CueAction::Release } },
            Kind::CueSet => {
                trigger(value)?;
                CommandBody::DeckCue { deck, action: CueAction::Set }
            }
            Kind::SeekBeats => CommandBody::DeckSeek { deck, to: SignedPosition::Beat(SignedBeat { beat: number(value)? }), relative: Some(true), quantize: None },
            Kind::Jog => CommandBody::DeckJog { deck, delta: number(value)?, mode: None },
            Kind::JogSearch => CommandBody::DeckJog { deck, delta: number(value)?, mode: Some(JogMode::Search) },
            Kind::JogTouch => CommandBody::DeckScratch { deck, on: flag(value)? },
            Kind::Tempo => CommandBody::DeckTempo { deck, ratio: Some(ranged(value)?), bpm: None, ramp: None },
            Kind::Keylock => CommandBody::DeckKeylock { deck, on: flag(value)? },
            Kind::Pitch => CommandBody::DeckPitch { deck, semitones: ranged(value)? },
            Kind::Sync => CommandBody::DeckSync { deck, mode: name(value)?, to: None },
            Kind::BeatgridShift => CommandBody::DeckBeatgridShift { deck, ms: ranged(value)? },
            Kind::BeatgridTap => {
                trigger(value)?;
                CommandBody::DeckBeatgridTap { deck }
            }
            Kind::BeatgridSetDownbeat => {
                trigger(value)?;
                CommandBody::DeckBeatgridSetDownbeat { deck, position: None }
            }
            Kind::LoopActive => CommandBody::DeckLoopActive { deck, on: flag(value)? },
            Kind::LoopBeats => {
                let beats = number(value)?;
                if beats == 0.0 {
                    CommandBody::DeckLoopClear { deck }
                } else {
                    CommandBody::DeckLoopSet { deck, beats: LoopBeats::try_from(beats).map_err(invalid)?, start: None, enable: Some(true) }
                }
            }
            Kind::LoopHalve => {
                trigger(value)?;
                CommandBody::DeckLoopResize { deck, factor: Factor::try_from(0.5).map_err(invalid)? }
            }
            Kind::LoopDouble => {
                trigger(value)?;
                CommandBody::DeckLoopResize { deck, factor: Factor::try_from(2.0).map_err(invalid)? }
            }
            Kind::LoopMove => CommandBody::DeckLoopMove { deck, beats: ranged(value)? },
            Kind::HotcueTrigger => CommandBody::DeckHotcueTrigger { deck, index: CueIndex::try_from(self.a as u8 + 1).map_err(invalid)?, action: if flag(value)? { PressAction::Press } else { PressAction::Release } },
            Kind::HotcueSet => {
                trigger(value)?;
                CommandBody::DeckHotcueSet { deck, index: CueIndex::try_from(self.a as u8 + 1).map_err(invalid)?, position: None }
            }
            Kind::HotcueClear => {
                trigger(value)?;
                CommandBody::DeckHotcueClear { deck, index: CueIndex::try_from(self.a as u8 + 1).map_err(invalid)? }
            }
            Kind::StemGain => CommandBody::DeckStemGain { deck, stem, gain: ranged(value)? },
            Kind::StemKill => CommandBody::DeckStemKill { deck, stem, on: flag(value)? },
            Kind::StemSolo => CommandBody::DeckStemSolo { deck, stem, on: flag(value)? },
            Kind::FxOn => CommandBody::DeckFxOn { deck, slot: slot?, on: flag(value)? },
            Kind::FxMix => CommandBody::DeckFxMix { deck, slot: slot?, mix: ranged(value)? },
            Kind::FxParam => CommandBody::DeckFxParam { deck, slot: FxSlot::try_from(self.a as u8 + 1).map_err(invalid)?, param: FxParam::try_from(self.b as u8 + 1).map_err(invalid)?, value: ranged(value)? },
            Kind::Eq => CommandBody::DeckEq { deck, band, gain: ranged(value)? },
            Kind::EqKill => CommandBody::DeckEqKill { deck, band, on: flag(value)? },
            Kind::Filter => CommandBody::DeckFilter { deck, value: ranged(value)? },
            Kind::Gain => CommandBody::MixerDeckGain { deck, gain: ranged(value)? },
            Kind::Fader => CommandBody::MixerDeckFader { deck, value: ranged(value)? },
            Kind::Xfade => CommandBody::MixerDeckXfade { deck, side: name(value)? },
            Kind::Pfl => CommandBody::MixerCueRoute { deck, on: flag(value)? },
            Kind::Crossfader => CommandBody::MixerCrossfader { value: ranged(value)? },
            Kind::CrossfaderCurve => CommandBody::MixerCrossfaderCurve { curve: name(value)? },
            Kind::MasterGain => CommandBody::MixerMasterGain { gain: ranged(value)? },
            Kind::CueGain => CommandBody::MixerCueGain { gain: ranged(value)? },
            Kind::CueMix => CommandBody::MixerCueMix { value: ranged(value)? },
            Kind::RecordActive => {
                if flag(value)? {
                    CommandBody::RecordStart { path: None }
                } else {
                    CommandBody::RecordStop
                }
            }
            Kind::SyncLocked | Kind::HotcueActive | Kind::Loaded | Kind::Ready | Kind::Bpm | Kind::Position | Kind::BeatPhase | Kind::Level | Kind::StemLevel | Kind::MasterLevel | Kind::CueLevel => unreachable!("read-only controls are refused above"),
        })
    }
}
