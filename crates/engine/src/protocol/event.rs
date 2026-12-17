//! Events from the engine to its clients (schema `engine-event`).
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", deny_unknown_fields)]
pub enum EventBody {
    #[serde(rename = "hello")]
    Hello { engine_version: NonEmpty, protocol: Protocol, sample_rate: u32 },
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
    },
    #[serde(rename = "capabilities")]
    Capabilities { devices: Vec<DeviceCaps> },
    #[serde(rename = "output.state")]
    OutputState {
        host: Host,
        mode: Mode,
        master: ActiveRoute,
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
        model_id: ModelId,
        duration_frames: Positive,
        sample_rate: u32,
        bpm: Bpm,
        beats_per_bar: BeatsPerBar,
        epoch: u64,
        load_ms: NonNegative,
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
        beat: NonNegative,
        bar: u64,
        step: Step,
        bpm: Bpm,
        tempo_ratio: TempoRatio,
        pitch_semitones: Semitones,
        keylock: bool,
        sync: SyncMode,
        sync_locked: bool,
        #[serde(rename = "loop", deserialize_with = "nullable")]
        looping: Option<LoopState>,
    },
    #[serde(rename = "meter")]
    Meter { master: Peak, cue: Peak, decks: Vec<DeckMeter> },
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
}

fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    super::types::nullable(deserializer)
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
        match &body {
            EventBody::ControlChanged { changes, .. } if changes.is_empty() => return Err(D::Error::custom("`changes` has at least one change")),
            EventBody::Meter { decks, .. } if decks.len() > 4 => return Err(D::Error::custom("`decks` has at most four decks")),
            _ => {}
        }
        Ok(Event { frame, body })
    }
}
