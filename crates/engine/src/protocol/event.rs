//! Events from the engine to its clients (schema `engine-event`).
use super::command::ClipRef;
use super::types::*;
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveRoute {
    pub device_id: NonEmpty,
    pub name: NonEmpty,
    pub channel_pair: ChannelPair,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceCaps {
    pub device_id: NonEmpty,
    pub name: NonEmpty,
    pub host: Host,
    pub modes: Vec<Mode>,
    pub min_frames: u32,
    pub default_frames: u32,
    pub supported_rates: Vec<u32>,
    pub exclusive_formats: Vec<SampleFormat>,
    pub channels: u32,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FallbackFrom {
    pub mode: Mode,
    pub reason: NonEmpty,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopState {
    pub active: bool,
    pub start_beat: NonNegative,
    pub end_beat: NonNegative,
}

/// Linear peak of left and right since the previous meter event.
pub type Peak = [NonNegative; 2];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StemPeaks {
    pub voice: Peak,
    pub drums: Peak,
    pub bass: Peak,
    pub rest: Peak,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckMeter {
    pub deck: Deck,
    pub peak: Peak,
    pub stems: StemPeaks,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub path: ControlPath,
    pub value: ControlValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceRole {
    Master,
    Cue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceChangeReason {
    User,
    Hotplug,
    DefaultChanged,
    Restored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderAheadState {
    Ok,
    Low,
    Starved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordState {
    Recording,
    Stopped,
    Failed,
}

/// `hello.grid`: the pad grid's size, with feature `pad_grid`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridSize {
    pub rows: GridSide,
    pub columns: GridSide,
}

/// `deck.state.slip` (1.2).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlipState {
    pub on: bool,
    #[serde(deserialize_with = "nullable")]
    pub shadow_beat: Option<NonNegative>,
}

/// `deck.state.edit` (1.2).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditState {
    pub region: u64,
    pub timeline_beat: NonNegative,
    pub timeline_beats: Positive,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowMeter {
    pub row: Row,
    pub peak: Peak,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadState {
    Empty,
    Loaded,
    Queued,
    Playing,
    Stopping,
}

/// A source span a clip capture copied: whole beats from any grid beat.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    pub source_beat: u64,
    pub beats: Positive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridReason {
    Shift,
    SetBpm,
    SetDownbeat,
    Tap,
    Scale,
    Reset,
}

/// A whole beat grid as `deck.beatgrid.changed` reports it: the `deck.load` shape with `beats_per_bar`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FullBeatGrid {
    pub beats: Vec<NonNegative>,
    pub bpm: Bpm,
    pub downbeat_index: u32,
    pub beats_per_bar: BeatsPerBar,
}

/// A source position as beats (null on a gridless deck) and milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    #[serde(deserialize_with = "nullable")]
    pub beat: Option<NonNegative>,
    pub ms: NonNegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotCueMark {
    pub index: CueIndex,
    #[serde(deserialize_with = "nullable")]
    pub beat: Option<NonNegative>,
    pub ms: NonNegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLoopMark {
    pub index: SavedIndex,
    pub start_beat: NonNegative,
    pub start_ms: NonNegative,
    pub beats: LoopBeats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParamUnit {
    #[serde(rename = "")]
    None,
    #[serde(rename = "beats")]
    Beats,
    #[serde(rename = "ms")]
    Ms,
    #[serde(rename = "hz")]
    Hz,
    #[serde(rename = "db")]
    Db,
    #[serde(rename = "bits")]
    Bits,
    #[serde(rename = "x")]
    Times,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamScale {
    Linear,
    Log,
    Steps,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxParamInfo {
    pub index: FxParam,
    pub name: NonEmpty,
    pub unit: ParamUnit,
    pub min: f64,
    pub max: f64,
    pub default: Unit,
    pub scale: ParamScale,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<f64>>,
    pub beat_synced: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxUnitInfo {
    pub id: FxUnitId,
    pub name: NonEmpty,
    pub release: bool,
    pub params: Vec<FxParamInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", deny_unknown_fields)]
pub enum EventBody {
    #[serde(rename = "hello")]
    Hello {
        engine_version: NonEmpty,
        protocol: Protocol,
        sample_rate: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        features: Option<Vec<Feature>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decks: Option<DeckCount>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<GridSize>,
    },
    #[serde(rename = "ack")]
    Ack {
        seq: u64,
        client: Client,
        applied_frame: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        late: Option<bool>,
    },
    #[serde(rename = "error")]
    Error {
        #[serde(deserialize_with = "nullable")]
        seq: Option<u64>,
        #[serde(deserialize_with = "nullable")]
        client: Option<Client>,
        code: ErrorCode,
        message: NonEmpty,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deck: Option<Deck>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        export_id: Option<Id>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row: Option<Row>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<Column>,
    },
    #[serde(rename = "capabilities")]
    Capabilities { devices: Vec<DeviceCaps> },
    #[serde(rename = "output.state")]
    OutputState {
        #[serde(deserialize_with = "nullable")]
        host: Option<Host>,
        mode: OutputMode,
        #[serde(deserialize_with = "nullable")]
        master: Option<ActiveRoute>,
        #[serde(deserialize_with = "nullable")]
        cue: Option<ActiveRoute>,
        sample_rate: u32,
        requested_frames: u32,
        granted_frames: u32,
        reported_latency_ms: NonNegative,
        #[serde(deserialize_with = "nullable")]
        measured_round_trip_ms: Option<NonNegative>,
        render_ahead_frames: u64,
        #[serde(deserialize_with = "nullable")]
        load_lead_ms: Option<NonNegative>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback_from: Option<FallbackFrom>,
    },
    #[serde(rename = "xrun")]
    Xrun { count: u64, late_count: u64, starved_count: u64, worst_wake_ms: NonNegative },
    #[serde(rename = "device.lost")]
    DeviceLost {
        role: DeviceRole,
        device_id: NonEmpty,
        #[serde(deserialize_with = "nullable")]
        fallback_device_id: Option<NonEmpty>,
    },
    #[serde(rename = "device.changed")]
    DeviceChanged { role: DeviceRole, device_id: NonEmpty, reason: DeviceChangeReason },
    #[serde(rename = "deck.loaded")]
    DeckLoaded {
        seq: u64,
        deck: Deck,
        track_hash: TrackHash,
        #[serde(deserialize_with = "nullable")]
        model_id: Option<ModelId>,
        duration_frames: Positive,
        sample_rate: u32,
        #[serde(deserialize_with = "nullable")]
        bpm: Option<Bpm>,
        #[serde(deserialize_with = "nullable")]
        beats_per_bar: Option<BeatsPerBar>,
        epoch: u64,
        load_ms: NonNegative,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gain_db: Option<TrimDb>,
    },
    #[serde(rename = "deck.ready")]
    DeckReady { seq: u64, deck: Deck, epoch: u64, start_frame: u64, ahead_frames: u64, prime_ms: NonNegative },
    #[serde(rename = "deck.state")]
    DeckState {
        deck: Deck,
        epoch: u64,
        loaded: bool,
        playing: bool,
        position_frame: u64,
        #[serde(deserialize_with = "nullable")]
        beat: Option<NonNegative>,
        #[serde(deserialize_with = "nullable")]
        bar: Option<u64>,
        #[serde(deserialize_with = "nullable")]
        step: Option<Step>,
        #[serde(deserialize_with = "nullable")]
        bpm: Option<Bpm>,
        tempo_ratio: TempoRatio,
        pitch_semitones: Semitones,
        keylock: bool,
        sync: SyncMode,
        sync_locked: bool,
        #[serde(rename = "loop", deserialize_with = "nullable")]
        looping: Option<LoopState>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        master: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantize: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverse: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trim_db: Option<TrimDb>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slip: Option<SlipState>,
        /// Absent from a 1.1 engine; `Some(None)` is the 1.2 `null` of a deck without an edit list.
        #[serde(default, deserialize_with = "some_nullable", skip_serializing_if = "Option::is_none")]
        edit: Option<Option<EditState>>,
    },
    #[serde(rename = "meter")]
    Meter {
        master: Peak,
        cue: Peak,
        decks: Vec<DeckMeter>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<Vec<RowMeter>>,
    },
    #[serde(rename = "control.changed")]
    ControlChanged { subscription: Id, snapshot: bool, changes: Vec<Change> },
    #[serde(rename = "render.ahead")]
    RenderAhead { deck: Deck, ahead_frames: u64, target_frames: Positive, state: RenderAheadState },
    #[serde(rename = "record.progress")]
    RecordProgress { state: RecordState, path: NonEmpty, frames: u64, bytes: u64 },
    #[serde(rename = "export.progress")]
    ExportProgress { export_id: Id, fraction: Unit },
    #[serde(rename = "export.done")]
    ExportDone { export_id: Id, path: NonEmpty, frames: Positive },
    /// A scheduled command `schedule.cancel` withdrew before it took effect.
    #[serde(rename = "schedule.cancelled")]
    ScheduleCancelled {
        seq: u64,
        client: Client,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<Id>,
    },
    #[serde(rename = "calibration.result")]
    CalibrationResult { round_trip_ms: NonNegative, round_trip_frames: u64 },
    #[serde(rename = "clock.state")]
    ClockState {
        bpm: Bpm,
        beat: NonNegative,
        bar: u64,
        bar_beat: NonNegative,
        beats_per_bar: BeatsPerBar,
        source: ClockSource,
        #[serde(deserialize_with = "nullable")]
        master_deck: Option<Deck>,
        pinned: bool,
        epoch: u64,
    },
    #[serde(rename = "clip.state")]
    ClipState {
        row: Row,
        column: Column,
        state: PadState,
        #[serde(deserialize_with = "nullable")]
        mode: Option<LaunchMode>,
        #[serde(deserialize_with = "nullable")]
        beats: Option<NonNegative>,
        #[serde(deserialize_with = "nullable")]
        follow_tempo: Option<bool>,
        #[serde(deserialize_with = "nullable")]
        at_beat: Option<NonNegative>,
        #[serde(deserialize_with = "nullable")]
        position_beats: Option<NonNegative>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u64>,
    },
    #[serde(rename = "clip.captured")]
    ClipCaptured {
        seq: u64,
        client: Client,
        deck: Deck,
        row: Row,
        column: Column,
        stems: Vec<Stem>,
        clip: ClipRef,
        source_regions: Vec<SourceSpan>,
        frames: Positive,
    },
    #[serde(rename = "deck.beatgrid.changed")]
    DeckBeatgridChanged {
        deck: Deck,
        reason: GridReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        renumbered: Option<bool>,
        #[serde(deserialize_with = "nullable")]
        beat_grid: Option<FullBeatGrid>,
    },
    #[serde(rename = "deck.cues.changed")]
    DeckCuesChanged { deck: Deck, cue_point: Mark, hot_cues: Vec<HotCueMark>, saved_loops: Vec<SavedLoopMark> },
    #[serde(rename = "fx.catalog")]
    FxCatalog { units: Vec<FxUnitInfo> },
}

fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    super::types::nullable(deserializer)
}

fn some_nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Whether a value comes twice.
fn repeats<T: PartialEq>(items: &[T]) -> bool {
    (1..items.len()).any(|i| items[..i].contains(&items[i]))
}

impl EventBody {
    /// The rules between fields, which the types alone do not state.
    fn check(&self) -> Result<(), &'static str> {
        match self {
            EventBody::ControlChanged { changes, .. } if changes.is_empty() => Err("`changes` has at least one change"),
            EventBody::Meter { decks, .. } if decks.len() > 4 => Err("`decks` has at most four decks"),
            EventBody::Meter { rows: Some(rows), .. } if rows.len() > 8 => Err("`rows` has at most eight rows"),
            EventBody::Hello { features: Some(features), .. } if repeats(features) => Err("`features` lists each feature once"),
            EventBody::OutputState { mode: OutputMode::None, host, master, cue, .. } if host.is_some() || master.is_some() || cue.is_some() => Err("with mode none, host, master and cue are null"),
            EventBody::OutputState { mode, host, master, .. } if *mode != OutputMode::None && (host.is_none() || master.is_none()) => Err("a device mode has a host and a master"),
            EventBody::OutputState { fallback_from: Some(_), mode: OutputMode::None, .. } => Err("the null backend falls back from nothing"),
            EventBody::ClipState { state: PadState::Empty, mode, beats, follow_tempo, .. } if mode.is_some() || beats.is_some() || follow_tempo.is_some() => Err("an empty pad has no mode, beats or follow_tempo"),
            EventBody::ClipState { state, mode, beats, follow_tempo, .. } if *state != PadState::Empty && (mode.is_none() || follow_tempo.is_none() || beats.is_none_or(|beats| beats.get() < 0.25)) => Err("a pad with a clip has its mode, beats and follow_tempo"),
            EventBody::ClockState { bar_beat, .. } if bar_beat.get() >= 12.0 => Err("`bar_beat` is below 12"),
            EventBody::ClipCaptured { stems, source_regions, .. } if stems.len() > 4 || repeats(stems) || source_regions.is_empty() => Err("a capture names its stems once each (none for a mix-only deck) and at least one source span"),
            EventBody::DeckBeatgridChanged { beat_grid: Some(grid), .. } if grid.beats.len() < 2 => Err("a beat grid has at least two beats"),
            EventBody::DeckCuesChanged { hot_cues, saved_loops, .. } if hot_cues.len() > 16 || saved_loops.len() > 8 => Err("at most 16 hot cues and 8 saved loops"),
            EventBody::FxCatalog { units } if units.iter().any(|unit| unit.params.len() > 8 || unit.params.iter().any(|param| (param.scale == ParamScale::Steps) != param.steps.as_ref().is_some_and(|steps| steps.len() >= 2))) => Err("a unit has at most 8 params, and exactly the steps params have two or more steps"),
            _ => Ok(()),
        }
    }
}

/// One message from the engine, stamped with the engine frame it was produced at.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub frame: u64,
    pub body: EventBody,
}

impl Event {
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("events serialize")
    }
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Value::Object(mut fields) = serde_json::to_value(&self.body).map_err(S::Error::custom)? else {
            return Err(S::Error::custom("an event body is an object"));
        };
        let mut message = Map::new();
        message.insert("v".into(), 1.into());
        message.insert("frame".into(), self.frame.into());
        message.append(&mut fields);
        Value::Object(message).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Value::Object(mut fields) = Value::deserialize(deserializer)? else {
            return Err(D::Error::custom("an event is a JSON object"));
        };
        if fields.remove("v").and_then(|v| v.as_u64()) != Some(1) {
            return Err(D::Error::custom("`v` must be 1"));
        }
        let frame = fields.remove("frame").and_then(|f| f.as_u64()).ok_or_else(|| D::Error::custom("`frame` must be a non-negative integer"))?;
        let body: EventBody = serde_json::from_value(Value::Object(fields)).map_err(D::Error::custom)?;
        body.check().map_err(D::Error::custom)?;
        Ok(Event { frame, body })
    }
}
