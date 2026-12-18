//! Commands from clients to the engine ([docs/engine-protocol.md], schema `engine-command`).
use super::types::*;
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackRef {
    pub plugin_id: NonEmpty,
    pub track_id: NonEmpty,
}

/// Names a stem cache entry (`engine-cache-ref`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheRef {
    pub track_hash: TrackHash,
    pub model_id: ModelId,
}

/// 1.2: an unsplit track, decoded from a file and played as one part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixSource {
    pub path: MixPath,
    pub track_hash: TrackHash,
}

/// A hot cue `deck.load` sets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCue {
    pub index: CueIndex,
    pub position: Position,
}

/// A saved loop: where it starts and how many beats it holds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLoop {
    pub start: Position,
    pub beats: LoopBeats,
}

/// A saved loop `deck.load` sets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLoopSlot {
    pub index: SavedIndex,
    pub start: Position,
    pub beats: LoopBeats,
}

/// One bar-snapped region of an edit list, in source beats from the first grid beat.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub source_beat: u64,
    pub beats: Positive,
}

/// A clip file and its musical length (`engine-clip-ref`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipRef {
    pub path: ClipPath,
    pub bpm: Bpm,
    pub beats: ClipBeats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<NonNegative>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<TrimDb>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeatGrid {
    /// Seconds from the start of the stems, ascending.
    pub beats: Vec<NonNegative>,
    pub bpm: Bpm,
    pub downbeat_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats_per_bar: Option<BeatsPerBar>,
}

/// Which pending scheduled commands `schedule.cancel` withdraws: those of a client, with a tag, or both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<Client>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<Id>,
}

impl ScheduleMatch {
    pub fn matches(&self, client: Client, tag: Option<&Id>) -> bool {
        self.client.is_none_or(|wanted| wanted == client) && self.tag.as_ref().is_none_or(|wanted| Some(wanted) == tag)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Ramp {
    Beats(RampInBeats),
    Frames(RampInFrames),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RampInBeats {
    pub beats: RampBeats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<RampCurve>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RampInFrames {
    pub frames: Positive,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<RampCurve>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CueAction {
    Press,
    Release,
    Set,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PressAction {
    Press,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JogMode {
    Auto,
    Bend,
    Scratch,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CalibrateAction {
    Start,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    Wav,
    Flac,
}

/// What a deck syncs to: the master clock or another deck.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SyncTarget {
    Master(MasterTag),
    Deck(Deck),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MasterTag {
    Master,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", deny_unknown_fields)]
pub enum CommandBody {
    #[serde(rename = "hello")]
    Hello { protocol: Protocol },
    #[serde(rename = "capabilities.query")]
    CapabilitiesQuery,
    #[serde(rename = "output.configure")]
    OutputConfigure {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<Host>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<OutputMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        buffer_frames: Option<BufferFrames>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample_rate: Option<OutputRate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample_format: Option<SampleFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow_fallback: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        master: Option<Route>,
        /// `Some(None)` disables cue.
        #[serde(default, deserialize_with = "some_nullable", skip_serializing_if = "Option::is_none")]
        cue: Option<Option<Route>>,
    },
    #[serde(rename = "output.calibrate")]
    OutputCalibrate { action: CalibrateAction },
    #[serde(rename = "deck.load")]
    DeckLoad {
        deck: Deck,
        track: TrackRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stems: Option<CacheRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mix: Option<MixSource>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beat_grid: Option<BeatGrid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prepare: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gain_db: Option<TrimDb>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cue_point: Option<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hot_cues: Option<Vec<SavedCue>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_loops: Option<Vec<SavedLoopSlot>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edit: Option<Vec<Region>>,
    },
    #[serde(rename = "deck.eject")]
    DeckEject { deck: Deck },
    #[serde(rename = "deck.play")]
    DeckPlay { deck: Deck },
    #[serde(rename = "deck.pause")]
    DeckPause { deck: Deck },
    #[serde(rename = "deck.cue")]
    DeckCue { deck: Deck, action: CueAction },
    #[serde(rename = "deck.cue.set")]
    DeckCueSet { deck: Deck, position: Position },
    #[serde(rename = "deck.seek")]
    DeckSeek {
        deck: Deck,
        to: SignedPosition,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relative: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantize: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<bool>,
    },
    #[serde(rename = "deck.jog")]
    DeckJog {
        deck: Deck,
        delta: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<JogMode>,
    },
    #[serde(rename = "deck.scratch")]
    DeckScratch { deck: Deck, on: bool },
    #[serde(rename = "deck.tempo")]
    DeckTempo {
        deck: Deck,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ratio: Option<TempoRatio>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bpm: Option<Bpm>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ramp: Option<Ramp>,
    },
    #[serde(rename = "deck.keylock")]
    DeckKeylock { deck: Deck, on: bool },
    #[serde(rename = "deck.pitch")]
    DeckPitch { deck: Deck, semitones: Semitones },
    #[serde(rename = "deck.sync")]
    DeckSync {
        deck: Deck,
        mode: SyncMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<SyncTarget>,
    },
    #[serde(rename = "deck.beatgrid.shift")]
    DeckBeatgridShift { deck: Deck, ms: ShiftMs },
    #[serde(rename = "deck.beatgrid.set_bpm")]
    DeckBeatgridSetBpm { deck: Deck, bpm: Bpm },
    #[serde(rename = "deck.beatgrid.set_downbeat")]
    DeckBeatgridSetDownbeat {
        deck: Deck,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<Position>,
    },
    #[serde(rename = "deck.beatgrid.tap")]
    DeckBeatgridTap { deck: Deck },
    #[serde(rename = "deck.beatgrid.scale")]
    DeckBeatgridScale { deck: Deck, factor: Factor },
    #[serde(rename = "deck.beatgrid.reset")]
    DeckBeatgridReset { deck: Deck },
    #[serde(rename = "deck.loop.set")]
    DeckLoopSet {
        deck: Deck,
        beats: LoopBeats,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<Position>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enable: Option<bool>,
    },
    #[serde(rename = "deck.loop.active")]
    DeckLoopActive { deck: Deck, on: bool },
    #[serde(rename = "deck.loop.resize")]
    DeckLoopResize { deck: Deck, factor: Factor },
    #[serde(rename = "deck.loop.move")]
    DeckLoopMove { deck: Deck, beats: LoopMoveBeats },
    #[serde(rename = "deck.loop.roll")]
    DeckLoopRoll { deck: Deck, beats: RollBeats, on: bool },
    #[serde(rename = "deck.loop.clear")]
    DeckLoopClear { deck: Deck },
    #[serde(rename = "deck.hotcue.set")]
    DeckHotcueSet {
        deck: Deck,
        index: CueIndex,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<Position>,
    },
    #[serde(rename = "deck.hotcue.trigger")]
    DeckHotcueTrigger { deck: Deck, index: CueIndex, action: PressAction },
    #[serde(rename = "deck.hotcue.clear")]
    DeckHotcueClear { deck: Deck, index: CueIndex },
    #[serde(rename = "deck.stem.gain")]
    DeckStemGain { deck: Deck, stem: Stem, gain: Gain },
    #[serde(rename = "deck.stem.kill")]
    DeckStemKill { deck: Deck, stem: Stem, on: bool },
    #[serde(rename = "deck.stem.solo")]
    DeckStemSolo { deck: Deck, stem: Stem, on: bool },
    #[serde(rename = "deck.fx.unit")]
    DeckFxUnit {
        deck: Deck,
        slot: FxSlot,
        #[serde(deserialize_with = "nullable")]
        unit: Option<FxUnitId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stems: Option<Vec<Stem>>,
    },
    #[serde(rename = "deck.fx.on")]
    DeckFxOn { deck: Deck, slot: FxSlot, on: bool },
    #[serde(rename = "deck.fx.mix")]
    DeckFxMix { deck: Deck, slot: FxSlot, mix: Unit },
    #[serde(rename = "deck.fx.param")]
    DeckFxParam { deck: Deck, slot: FxSlot, param: FxParam, value: Unit },
    #[serde(rename = "deck.quantize")]
    DeckQuantize { deck: Deck, on: bool },
    #[serde(rename = "deck.slip")]
    DeckSlip { deck: Deck, on: bool },
    #[serde(rename = "deck.reverse")]
    DeckReverse { deck: Deck, on: bool },
    #[serde(rename = "deck.censor")]
    DeckCensor { deck: Deck, on: bool },
    #[serde(rename = "deck.trim")]
    DeckTrim { deck: Deck, gain_db: TrimDb },
    #[serde(rename = "deck.loop.saved.set")]
    DeckLoopSavedSet {
        deck: Deck,
        index: SavedIndex,
        #[serde(rename = "loop", deserialize_with = "nullable")]
        saved: Option<SavedLoop>,
    },
    #[serde(rename = "deck.loop.recall")]
    DeckLoopRecall { deck: Deck, index: SavedIndex },
    #[serde(rename = "deck.edit.set")]
    DeckEditSet {
        deck: Deck,
        #[serde(deserialize_with = "nullable")]
        regions: Option<Vec<Region>>,
    },
    #[serde(rename = "deck.fx.release")]
    DeckFxRelease { deck: Deck, slot: FxSlot },
    #[serde(rename = "fx.catalog.query")]
    FxCatalogQuery,
    #[serde(rename = "fx.master.unit")]
    FxMasterUnit {
        slot: MasterSlot,
        #[serde(deserialize_with = "nullable")]
        unit: Option<FxUnitId>,
    },
    #[serde(rename = "fx.master.on")]
    FxMasterOn { slot: MasterSlot, on: bool },
    #[serde(rename = "fx.master.mix")]
    FxMasterMix { slot: MasterSlot, mix: Unit },
    #[serde(rename = "fx.master.param")]
    FxMasterParam { slot: MasterSlot, param: FxParam, value: Unit },
    #[serde(rename = "clock.set_tempo")]
    ClockSetTempo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bpm: Option<Bpm>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beats_per_bar: Option<BeatsPerBar>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ramp: Option<Ramp>,
    },
    #[serde(rename = "clock.tap")]
    ClockTap,
    #[serde(rename = "clock.nudge")]
    ClockNudge { beats: NudgeBeats },
    #[serde(rename = "clock.source")]
    ClockSourceSet {
        source: ClockSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deck: Option<Deck>,
    },
    #[serde(rename = "clip.load")]
    ClipLoad {
        row: Row,
        column: Column,
        clip: ClipRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<LaunchMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        follow_tempo: Option<bool>,
    },
    #[serde(rename = "clip.unload")]
    ClipUnload { row: Row, column: Column },
    #[serde(rename = "clip.launch")]
    ClipLaunch {
        row: Row,
        column: Column,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantize: Option<Quantize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<PressAction>,
    },
    #[serde(rename = "clip.stop")]
    ClipStop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row: Option<Row>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<AllRows>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantize: Option<Quantize>,
    },
    #[serde(rename = "column.launch")]
    ColumnLaunch {
        column: Column,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantize: Option<Quantize>,
    },
    #[serde(rename = "grid.quantize")]
    GridQuantize { value: Quantize },
    #[serde(rename = "row.gain")]
    RowGain { row: Row, gain: Gain },
    #[serde(rename = "row.mute")]
    RowMute { row: Row, on: bool },
    #[serde(rename = "row.filter")]
    RowFilter { row: Row, value: Bipolar },
    #[serde(rename = "row.cue")]
    RowCue { row: Row, on: bool },
    #[serde(rename = "clip.capture")]
    ClipCapture {
        deck: Deck,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stems: Option<Vec<Stem>>,
        bars: Bars,
        row: Row,
        column: Column,
        path: WavPath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<LaunchMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        launch: Option<bool>,
    },
    #[serde(rename = "deck.eq")]
    DeckEq { deck: Deck, band: Band, gain: Gain },
    #[serde(rename = "deck.eq.kill")]
    DeckEqKill { deck: Deck, band: Band, on: bool },
    #[serde(rename = "deck.filter")]
    DeckFilter { deck: Deck, value: Bipolar },
    #[serde(rename = "mixer.crossfader")]
    MixerCrossfader { value: Bipolar },
    #[serde(rename = "mixer.crossfader.curve")]
    MixerCrossfaderCurve { curve: CrossfaderCurve },
    #[serde(rename = "mixer.deck.gain")]
    MixerDeckGain { deck: Deck, gain: Gain },
    #[serde(rename = "mixer.deck.fader")]
    MixerDeckFader { deck: Deck, value: Unit },
    #[serde(rename = "mixer.deck.xfade")]
    MixerDeckXfade { deck: Deck, side: Side },
    #[serde(rename = "mixer.cue.route")]
    MixerCueRoute { deck: Deck, on: bool },
    #[serde(rename = "mixer.cue.mix")]
    MixerCueMix { value: Unit },
    #[serde(rename = "mixer.cue.gain")]
    MixerCueGain { gain: Gain },
    #[serde(rename = "mixer.master.gain")]
    MixerMasterGain { gain: Gain },
    #[serde(rename = "record.configure")]
    RecordConfigure {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<NonEmpty>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<AudioFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bit_depth: Option<BitDepth>,
    },
    #[serde(rename = "record.start")]
    RecordStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<NonEmpty>,
    },
    #[serde(rename = "record.stop")]
    RecordStop,
    #[serde(rename = "export.start")]
    ExportStart {
        export_id: Id,
        path: NonEmpty,
        format: AudioFormat,
        sample_rate: ExportRate,
        bit_depth: BitDepth,
        duration_frames: Positive,
        script: Vec<Command>,
    },
    #[serde(rename = "export.cancel")]
    ExportCancel { export_id: Id },
    #[serde(rename = "schedule.cancel")]
    ScheduleCancel {
        #[serde(rename = "match")]
        filter: ScheduleMatch,
    },
    #[serde(rename = "control.set")]
    ControlSet { path: ControlPath, value: ControlValue },
    #[serde(rename = "state.subscribe")]
    StateSubscribe { id: Id, paths: Vec<ControlPattern>, rate_hz: RateHz },
    #[serde(rename = "state.unsubscribe")]
    StateUnsubscribe { id: Id },
}

fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    super::types::nullable(deserializer)
}

fn some_nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

/// One message from a client.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub seq: u64,
    pub client: Client,
    pub at: Option<At>,
    /// Names a scheduled command for `schedule.cancel`; only with `at`.
    pub tag: Option<Id>,
    pub body: CommandBody,
}

/// Why a message is not a command, and what to tell the client.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub code: ErrorCode,
    pub message: String,
    /// Read from the message when it got that far.
    pub seq: Option<u64>,
    pub client: Option<Client>,
}

impl ParseError {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), seq: None, client: None }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for ParseError {}

impl Command {
    /// Reads one JSON message and applies every rule of the schema.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let value: Value = serde_json::from_str(text).map_err(|e| ParseError::new(ErrorCode::BadMessage, format!("not valid JSON: {e}")))?;
        Self::from_value(value)
    }

    pub fn from_value(value: Value) -> Result<Self, ParseError> {
        let Value::Object(mut fields) = value else {
            return Err(ParseError::new(ErrorCode::BadMessage, "a command is a JSON object"));
        };
        let seq = fields.get("seq").and_then(Value::as_u64);
        let client = fields.get("client").and_then(|c| serde_json::from_value(c.clone()).ok());
        let located = |mut error: ParseError| {
            error.seq = seq;
            error.client = client;
            error
        };
        match fields.remove("v") {
            Some(Value::Number(v)) if v.as_u64() == Some(1) => {}
            Some(Value::Number(v)) if v.as_u64().is_some_and(|v| v > 1) => return Err(located(ParseError::new(ErrorCode::VersionMismatch, "this engine speaks protocol 1"))),
            _ => return Err(located(ParseError::new(ErrorCode::BadMessage, "`v` must be 1"))),
        }
        let mut take = |name: &str| fields.remove(name).ok_or_else(|| located(ParseError::new(ErrorCode::BadMessage, format!("`{name}` is missing"))));
        let (seq_value, client_value) = (take("seq")?, take("client")?);
        let at = fields.remove("at");
        let tag = fields.remove("tag");
        let seq = serde_json::from_value(seq_value).map_err(|e| located(ParseError::new(ErrorCode::BadMessage, format!("`seq`: {e}"))))?;
        let client = serde_json::from_value(client_value).map_err(|e| located(ParseError::new(ErrorCode::BadMessage, format!("`client`: {e}"))))?;
        let at = at.map(serde_json::from_value).transpose().map_err(|e| classify(e, seq, client))?;
        let tag = tag.map(serde_json::from_value).transpose().map_err(|e| classify(e, seq, client))?;
        let body = serde_json::from_value(Value::Object(fields)).map_err(|e| classify(e, seq, client))?;
        let command = Command { seq, client, at, tag, body };
        command.check().map_err(|(code, message)| ParseError { code, message, seq: Some(seq), client: Some(client) })?;
        Ok(command)
    }

    /// The rules between fields, which the types alone do not state.
    fn check(&self) -> Result<(), (ErrorCode, String)> {
        let invalid = |message: &str| Err((ErrorCode::InvalidValue, message.to_owned()));
        if self.tag.is_some() && self.at.is_none() {
            return invalid("`tag` names a scheduled command and needs `at`");
        }
        match &self.body {
            CommandBody::DeckSeek { to, relative, .. } if relative != &Some(true) && to.absolute().is_none() => invalid("an absolute seek position is never negative"),
            CommandBody::DeckTempo { ratio, bpm, .. } if ratio.is_some() == bpm.is_some() => invalid("deck.tempo takes exactly one of `ratio` and `bpm`"),
            CommandBody::OutputConfigure { host: None, mode: None, buffer_frames: None, sample_rate: None, master: None, cue: None, .. } => invalid("output.configure needs at least one of host, mode, buffer_frames, sample_rate, master, cue"),
            CommandBody::OutputConfigure { mode: Some(OutputMode::None), host, buffer_frames, sample_rate, sample_format, allow_fallback, master, cue } if host.is_some() || buffer_frames.is_some() || sample_rate.is_some() || sample_format.is_some() || allow_fallback.is_some() || master.is_some() || cue.is_some() => invalid("output.configure with mode none takes nothing else"),
            CommandBody::RecordConfigure { directory: None, format: None, bit_depth: None } => invalid("record.configure needs at least one of directory, format, bit_depth"),
            CommandBody::DeckFxUnit { stems: Some(stems), .. } | CommandBody::ClipCapture { stems: Some(stems), .. } if stems.is_empty() || stems.len() > 4 || repeats(stems) => invalid("`stems` lists each stem at most once"),
            CommandBody::DeckLoad { stems, mix, .. } if stems.is_some() == mix.is_some() => invalid("deck.load takes exactly one of `stems` and `mix`"),
            CommandBody::DeckLoad { hot_cues: Some(cues), .. } if cues.len() > 16 || repeats(&cues.iter().map(|cue| cue.index.get()).collect::<Vec<_>>()) => invalid("`hot_cues` has at most 16 cues with distinct indices"),
            CommandBody::DeckLoad { saved_loops: Some(loops), .. } if loops.len() > 8 || repeats(&loops.iter().map(|saved| saved.index.get()).collect::<Vec<_>>()) => invalid("`saved_loops` has at most 8 loops with distinct indices"),
            CommandBody::DeckLoad { edit: Some(regions), .. } | CommandBody::DeckEditSet { regions: Some(regions), .. } if regions.is_empty() || regions.len() > 512 => invalid("an edit list has 1 to 512 regions"),
            CommandBody::DeckLoad { beat_grid: Some(grid), .. } => grid.check(),
            CommandBody::ClockSetTempo { bpm: None, beats_per_bar: None, .. } => invalid("clock.set_tempo needs `bpm`, `beats_per_bar` or both"),
            CommandBody::ClockSetTempo { bpm: None, ramp: Some(_), .. } => invalid("a clock ramp needs `bpm`"),
            CommandBody::ClockSourceSet { source: ClockSource::Internal, deck: Some(_) } => invalid("only clock source deck names a deck"),
            CommandBody::ClipStop { row, all, .. } if row.is_some() == all.is_some() => invalid("clip.stop takes exactly one of `row` and `all`"),
            CommandBody::StateSubscribe { paths, .. } if paths.is_empty() || paths.len() > 64 || (1..paths.len()).any(|i| paths[..i].contains(&paths[i])) => invalid("`paths` has 1 to 64 distinct patterns"),
            CommandBody::ExportStart { script, .. } if script.is_empty() => invalid("an export script has at least one command"),
            CommandBody::ExportStart { script, .. } if frames_decrease(script) => invalid("an export script lists its commands in the order of their `at.frame`"),
            CommandBody::ScheduleCancel { filter } if filter.client.is_none() && filter.tag.is_none() => invalid("schedule.cancel needs a `client`, a `tag` or both to match"),
            _ => Ok(()),
        }
    }
}

/// Whether a value comes twice.
fn repeats<T: PartialEq>(items: &[T]) -> bool {
    (1..items.len()).any(|i| items[..i].contains(&items[i]))
}

/// Whether a later `at.frame` of a script is earlier than one before it; commands without `at` run where the script is.
fn frames_decrease(script: &[Command]) -> bool {
    let frames: Vec<u64> = script.iter().filter_map(|command| if let Some(At::Frame(at)) = command.at { Some(at.frame) } else { None }).collect();
    frames.windows(2).any(|pair| pair[1] < pair[0])
}

impl BeatGrid {
    fn check(&self) -> Result<(), (ErrorCode, String)> {
        let invalid = |message: &str| Err((ErrorCode::InvalidValue, message.to_owned()));
        if self.beats.len() < 2 || self.beats.windows(2).any(|pair| pair[1].get() <= pair[0].get()) {
            return invalid("`beats` has at least two beats, strictly ascending");
        }
        if self.downbeat_index as usize >= self.beats.len() {
            return invalid("`downbeat_index` points into `beats`");
        }
        Ok(())
    }
}

fn classify(error: serde_json::Error, seq: u64, client: Client) -> ParseError {
    let text = error.to_string();
    let code = if text.contains(OUT_OF_RANGE) {
        ErrorCode::InvalidValue
    } else if text.starts_with("unknown variant") && text.contains("`capabilities.query`") {
        // The expected variants of the command names, as opposed to those of a stem or a mode.
        ErrorCode::UnsupportedCommand
    } else {
        ErrorCode::BadMessage
    };
    ParseError { code, message: text, seq: Some(seq), client: Some(client) }
}

impl Serialize for Command {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Value::Object(mut fields) = serde_json::to_value(&self.body).map_err(S::Error::custom)? else {
            return Err(S::Error::custom("a command body is an object"));
        };
        let mut message = Map::new();
        message.insert("v".into(), 1.into());
        message.insert("seq".into(), self.seq.into());
        message.insert("client".into(), serde_json::to_value(self.client).map_err(S::Error::custom)?);
        if let Some(at) = &self.at {
            message.insert("at".into(), serde_json::to_value(at).map_err(S::Error::custom)?);
        }
        if let Some(tag) = &self.tag {
            message.insert("tag".into(), serde_json::to_value(tag).map_err(S::Error::custom)?);
        }
        message.append(&mut fields);
        Value::Object(message).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Command::from_value(value).map_err(D::Error::custom)
    }
}
