//! Parsing and loader-time validation of mapping files (`docs/controller-mapping.md`, "Validation"),
//! formats 1.0 (`schema: 1`) and 1.1 (`schema: 1.1`).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::OnceLock;

use regex::Regex;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::catalog::{Access, Catalog, Control, ControlType};
use crate::commands::NumericParam;
use crate::curve::Curve;
use crate::message::{InKind, InMsg, OutKind, OutMsg};
use crate::state::{pad_mode_index, DeckSel, GridSize, MappingPath, PathRef, StateSpec, PAD_MODES};
use crate::value::ControlValue;

const MAX_FILE_BYTES: usize = 1 << 20;
const SCHEMA: &str = include_str!("../../../schemas/mapping.schema.json");

/// One validation failure (or, in [`Mapping::warnings`], a notice): a JSON pointer into the file and a reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    pub pointer: String,
    pub reason: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.pointer, self.reason)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonMode {
    Momentary,
    Toggle,
    Press,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EncoderMode {
    Absolute,
    RelativeTwos,
    RelativeSigned,
    RelativeOffset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Takeover {
    Jump,
    Pickup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum LayerMode {
    Hold,
    Latch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextFormat {
    Decimal0,
    Decimal1,
    Decimal2,
    Integer,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Blink {
    Flash,
    Pulse,
}

/// Where the neutral value of a `deadzone` sits in the travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Neutral {
    Centre,
    Start,
}

#[derive(Clone, Debug)]
pub struct Continuous {
    pub range: (f64, f64),
    pub curve: Curve,
    pub invert: bool,
    pub deadzone: f64,
    pub neutral: Neutral,
    pub detent: f64,
    /// The curve's value at the middle of travel, as a fraction of `range`.
    pub centre: f64,
    pub round: bool,
    /// Soft takeover threshold, when `takeover` is `pickup`.
    pub pickup: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct ButtonAction {
    pub ty: ControlType,
    pub button: ButtonMode,
    pub value: Option<ControlValue>,
    /// Written on release by a momentary binding on a non-bool target (1.1).
    pub release_value: Option<ControlValue>,
}

#[derive(Clone, Debug)]
pub struct LongPress {
    pub ms: u64,
    pub path: PathRef,
    pub action: ButtonAction,
}

/// An encoder driving a numeric command param (`delta`).
#[derive(Clone, Debug)]
pub struct Delta {
    pub param: String,
    pub step: f64,
    pub numeric: NumericParam,
    pub mode: EncoderMode,
    pub sensitivity: f64,
}

/// A registry command bound to an input (1.1).
#[derive(Clone, Debug)]
pub struct CommandBinding {
    pub id: String,
    /// Fixed params; `{"$from": ...}` values are filled when the input fires.
    pub params: Map<String, Value>,
    pub momentary: bool,
    /// The registry offers it in the Booth workspace.
    pub booth: bool,
    pub delta: Option<Delta>,
}

#[derive(Clone, Debug)]
pub enum Action {
    Continuous { path: PathRef, c: Continuous },
    Relative { path: PathRef, mode: EncoderMode, sensitivity: f64 },
    Button { path: PathRef, action: ButtonAction, long: Option<LongPress> },
    Command(CommandBinding),
}

/// A pad-mode condition (`when`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct When {
    pub deck: DeckSel,
    /// Indices into [`PAD_MODES`].
    pub modes: Vec<usize>,
}

/// Velocity written to a float target on press (1.1).
#[derive(Clone, Debug)]
pub struct Velocity {
    pub path: PathRef,
    pub range: (f64, f64),
    pub curve: Curve,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub on: InMsg,
    pub action: Action,
    pub when: Option<When>,
    pub velocity: Option<Velocity>,
    /// JSON pointer of the entry, e.g. `/inputs/3`; names the binding in command fires and logs.
    pub pointer: String,
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub id: String,
    pub modifier: InMsg,
    pub latch: bool,
    pub inputs: Vec<Binding>,
}

#[derive(Clone, Debug)]
pub struct MidiSend {
    pub to: OutMsg,
    pub value: Option<u8>,
}

/// A palette colour: the device's palette entry or an RGB triple.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Index(u8),
    Rgb([u8; 3]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSpec {
    pub paint: Paint,
    pub blink: Option<Blink>,
}

#[derive(Clone, Debug)]
pub struct ColorEncoding {
    pub map: HashMap<String, ColorSpec>,
    pub otherwise: Option<ColorSpec>,
    pub off: Paint,
    /// Zero-based channels for device-timed blink, set only when the `to` supports it.
    pub native_flash: Option<u8>,
    pub native_pulse: Option<u8>,
}

#[derive(Clone, Debug)]
pub enum Encoding {
    Values { map: HashMap<String, u8>, otherwise: Option<u8> },
    Scale { input: (f64, f64), output: (u8, u8), curve: Curve },
    Text { format: TextFormat, width: usize },
    Color(ColorEncoding),
}

#[derive(Clone, Debug)]
pub struct Output {
    pub state: PathRef,
    pub to: OutMsg,
    pub encoding: Encoding,
    pub max_rate_hz: u32,
    pub when: Option<When>,
}

#[derive(Clone, Debug)]
pub struct Matcher {
    pub input: Regex,
    pub output: Option<Regex>,
    pub usb: Vec<(u16, u16)>,
    /// Explicit `portIndex`; without it every name-matching port is its own device instance.
    pub port_index: Option<usize>,
    pub priority: i32,
}

/// A validated mapping, ready to dispatch and drive feedback.
#[derive(Clone, Debug)]
pub struct Mapping {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The file declared `schema: 1.1`.
    pub v1_1: bool,
    pub matcher: Matcher,
    pub init: Vec<MidiSend>,
    pub reset: Vec<MidiSend>,
    pub inputs: Vec<Binding>,
    pub layers: Vec<Layer>,
    pub outputs: Vec<Output>,
    /// Focus, pad modes and grid view the instance state starts from.
    pub state: StateSpec,
    pub blink_max_hz: u32,
    /// Loaded, but something will not act (one per mapping that binds `deck.N.jog.touch`).
    pub warnings: Vec<LoadError>,
}

#[derive(Deserialize)]
struct RawMapping {
    schema: f64,
    id: String,
    name: String,
    version: String,
    #[serde(rename = "match")]
    matcher: RawMatch,
    init: Option<Vec<RawSend>>,
    reset: Option<Vec<RawSend>>,
    inputs: Vec<RawInput>,
    layers: Option<Vec<RawLayer>>,
    outputs: Option<Vec<RawOutput>>,
    focus: Option<RawFocus>,
    #[serde(rename = "padModes")]
    pad_modes: Option<RawPadModes>,
    grid: Option<RawGrid>,
    palettes: Option<HashMap<String, RawPalette>>,
    #[serde(rename = "blinkMaxHz")]
    blink_max_hz: Option<u32>,
}

#[derive(Deserialize)]
struct RawFocus {
    decks: Vec<u8>,
    default: Option<u8>,
}

#[derive(Deserialize)]
struct RawPadModes {
    decks: Vec<u8>,
    modes: Vec<String>,
    default: Option<String>,
}

#[derive(Deserialize)]
struct RawGrid {
    rows: u8,
    columns: u8,
}

#[derive(Deserialize)]
struct RawChannel {
    channel: String,
}

#[derive(Deserialize)]
struct RawNative {
    flash: Option<RawChannel>,
    pulse: Option<RawChannel>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum RawPalette {
    Index { colors: HashMap<String, u8>, native: Option<RawNative> },
    Rgb { colors: HashMap<String, [u8; 3]> },
}

#[derive(Deserialize)]
struct RawMatch {
    midi: RawMidiMatch,
    priority: Option<i32>,
}

#[derive(Deserialize)]
struct RawMidiMatch {
    #[serde(rename = "in")]
    input: String,
    out: Option<String>,
    usb: Option<Vec<RawUsb>>,
    #[serde(rename = "portIndex")]
    port_index: Option<usize>,
}

#[derive(Deserialize)]
struct RawUsb {
    vendor: String,
    product: String,
}

#[derive(Deserialize)]
struct RawSend {
    to: String,
    value: Option<u8>,
}

#[derive(Deserialize)]
struct RawScale {
    range: Option<[f64; 2]>,
    curve: Option<Curve>,
    invert: Option<bool>,
    deadzone: Option<f64>,
    detent: Option<f64>,
    center: Option<f64>,
}

#[derive(Deserialize)]
struct RawLong {
    ms: u64,
    control: String,
    value: Option<Value>,
    button: Option<ButtonMode>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawDeckSel {
    Deck(u8),
    Named(String),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct RawWhen {
    deck: Option<RawDeckSel>,
    #[serde(rename = "padMode")]
    pad_mode: OneOrMany,
}

#[derive(Deserialize)]
struct RawVelocity {
    control: String,
    range: Option<[f64; 2]>,
    curve: Option<Curve>,
}

#[derive(Deserialize)]
struct RawDelta {
    param: String,
    step: Option<f64>,
}

#[derive(Deserialize)]
struct RawInput {
    on: String,
    control: Option<String>,
    command: Option<String>,
    params: Option<Map<String, Value>>,
    delta: Option<RawDelta>,
    value: Option<Value>,
    #[serde(rename = "releaseValue")]
    release_value: Option<Value>,
    button: Option<ButtonMode>,
    mode: Option<EncoderMode>,
    scale: Option<RawScale>,
    sensitivity: Option<f64>,
    takeover: Option<Takeover>,
    #[serde(rename = "pickupThreshold")]
    pickup_threshold: Option<f64>,
    #[serde(rename = "longPress")]
    long_press: Option<RawLong>,
    when: Option<RawWhen>,
    velocity: Option<RawVelocity>,
}

#[derive(Deserialize)]
struct RawLayer {
    id: String,
    on: String,
    mode: Option<LayerMode>,
    inputs: Vec<RawInput>,
}

#[derive(Deserialize)]
struct RawOutScale {
    #[serde(rename = "in")]
    input: [f64; 2],
    out: [u8; 2],
    curve: Option<Curve>,
}

#[derive(Deserialize)]
struct RawText {
    format: TextFormat,
    width: usize,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawColorSpec {
    Name(String),
    Blink { color: String, blink: Blink },
}

#[derive(Deserialize)]
struct RawColor {
    palette: String,
    map: HashMap<String, RawColorSpec>,
    otherwise: Option<RawColorSpec>,
}

#[derive(Deserialize)]
struct RawOutput {
    state: String,
    to: String,
    values: Option<HashMap<String, u8>>,
    otherwise: Option<u8>,
    scale: Option<RawOutScale>,
    text: Option<RawText>,
    color: Option<RawColor>,
    when: Option<RawWhen>,
    #[serde(rename = "maxRateHz")]
    max_rate_hz: Option<u32>,
}

struct Errors(Vec<LoadError>);

impl Errors {
    fn add(&mut self, pointer: impl Into<String>, reason: impl Into<String>) {
        self.0.push(LoadError { pointer: pointer.into(), reason: reason.into() });
    }
}

impl Mapping {
    /// Validates `text` against the schema and every loader-time rule. On failure nothing is returned
    /// but the complete list of errors.
    pub fn load(text: &str, catalog: &Catalog) -> Result<Self, Vec<LoadError>> {
        let doc = parse_document(text)?;
        let raw: RawMapping = serde_json::from_value(doc).map_err(|e| vec![LoadError { pointer: String::new(), reason: e.to_string() }])?;
        let mut errors = Errors(Vec::new());
        let mapping = compile(&raw, catalog, &mut errors);
        match mapping {
            Some(mapping) if errors.0.is_empty() => Ok(mapping),
            _ => Err(errors.0),
        }
    }

    /// All binding sets: the base inputs and each layer's inputs.
    pub fn binding_sets(&self) -> impl Iterator<Item = &[Binding]> {
        std::iter::once(self.inputs.as_slice()).chain(self.layers.iter().map(|l| l.inputs.as_slice()))
    }
}

/// Size limit, JSON syntax, duplicate keys, then the schema.
pub fn parse_document(text: &str) -> Result<Value, Vec<LoadError>> {
    let one = |pointer: &str, reason: String| vec![LoadError { pointer: pointer.to_string(), reason }];
    if text.len() > MAX_FILE_BYTES {
        return Err(one("", format!("file is {} bytes, the limit is {MAX_FILE_BYTES}", text.len())));
    }
    let mut duplicates = Vec::new();
    let mut de = serde_json::Deserializer::from_str(text);
    Walk { path: String::new(), duplicates: &mut duplicates }
        .deserialize(&mut de)
        .and_then(|()| de.end())
        .map_err(|e| one("", format!("invalid JSON: {e}")))?;
    if !duplicates.is_empty() {
        return Err(duplicates);
    }
    let doc: Value = serde_json::from_str(text).map_err(|e| one("", format!("invalid JSON: {e}")))?;
    let errors: Vec<LoadError> = schema()
        .iter_errors(&doc)
        .map(|e| LoadError { pointer: e.instance_path().to_string(), reason: e.to_string() })
        .collect();
    if errors.is_empty() {
        Ok(doc)
    } else {
        Err(errors)
    }
}

fn schema() -> &'static jsonschema::Validator {
    static VALIDATOR: OnceLock<jsonschema::Validator> = OnceLock::new();
    VALIDATOR.get_or_init(|| {
        let schema: Value = serde_json::from_str(SCHEMA).expect("the embedded mapping schema is valid JSON");
        jsonschema::validator_for(&schema).expect("the embedded mapping schema compiles")
    })
}

/// Walks the JSON text once and records every repeated object key with its pointer.
struct Walk<'a> {
    path: String,
    duplicates: &'a mut Vec<LoadError>,
}

impl<'de> DeserializeSeed<'de> for Walk<'_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Walk<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut index = 0;
        while seq.next_element_seed(Walk { path: format!("{}/{index}", self.path), duplicates: self.duplicates })?.is_some() {
            index += 1;
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seen = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            let path = format!("{}/{}", self.path, key.replace('~', "~0").replace('/', "~1"));
            if !seen.insert(key) {
                self.duplicates.push(LoadError { pointer: path.clone(), reason: "duplicate object key".into() });
            }
            map.next_value_seed(Walk { path, duplicates: self.duplicates })?;
        }
        Ok(())
    }
}


/// A palette as the loader resolved it.
enum Palette {
    Index { colors: HashMap<String, u8>, flash: Option<u8>, pulse: Option<u8> },
    Rgb { colors: HashMap<String, [u8; 3]> },
}

impl Palette {
    fn paint(&self, name: &str) -> Option<Paint> {
        match self {
            Self::Index { colors, .. } => colors.get(name).map(|c| Paint::Index(*c)),
            Self::Rgb { colors } => colors.get(name).map(|c| Paint::Rgb(*c)),
        }
    }
}

/// What every binding is checked against.
struct Ctx<'a> {
    catalog: &'a Catalog,
    v1_1: bool,
    focus: Option<Vec<u8>>,
    pad_decks: Option<Vec<u8>>,
    modes: Vec<usize>,
    grid: Option<GridSize>,
    palettes: HashMap<String, Palette>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    Write,
    Read,
}

fn channel_index(text: &str) -> Option<u8> {
    text.strip_prefix("ch").and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=16).contains(n)).map(|n| n - 1)
}

fn compile(raw: &RawMapping, catalog: &Catalog, errors: &mut Errors) -> Option<Mapping> {
    let v1_1 = raw.schema > 1.0;
    let matcher = compile_match(&raw.matcher, errors);
    let init = compile_sends("/init", raw.init.as_deref().unwrap_or(&[]), errors);
    let reset = compile_sends("/reset", raw.reset.as_deref().unwrap_or(&[]), errors);
    let state = compile_state(raw, errors);
    let palettes = raw
        .palettes
        .iter()
        .flatten()
        .map(|(name, p)| {
            let palette = match p {
                RawPalette::Index { colors, native } => {
                    let chan = |c: Option<&RawChannel>| c.and_then(|c| channel_index(&c.channel));
                    Palette::Index {
                        colors: colors.clone(),
                        flash: chan(native.as_ref().and_then(|n| n.flash.as_ref())),
                        pulse: chan(native.as_ref().and_then(|n| n.pulse.as_ref())),
                    }
                }
                RawPalette::Rgb { colors } => Palette::Rgb { colors: colors.clone() },
            };
            (name.clone(), palette)
        })
        .collect();
    let ctx = Ctx {
        catalog,
        v1_1,
        focus: raw.focus.as_ref().map(|f| f.decks.clone()),
        pad_decks: raw.pad_modes.as_ref().map(|p| p.decks.clone()),
        modes: state.modes.clone(),
        grid: state.view,
        palettes,
    };

    let inputs = compile_set("/inputs", &raw.inputs, &ctx, errors);
    check_shared_on("/inputs", &inputs, errors);

    let mut layers = Vec::new();
    let mut layer_sets: Vec<(String, Vec<Option<Binding>>)> = Vec::new();
    let mut modifiers: Vec<Option<InMsg>> = Vec::new();
    for (i, layer) in raw.layers.iter().flatten().enumerate() {
        let ptr = format!("/layers/{i}");
        let modifier = parse_in(&format!("{ptr}/on"), &layer.on, errors);
        let bindings = compile_set(&format!("{ptr}/inputs"), &layer.inputs, &ctx, errors);
        check_shared_on(&format!("{ptr}/inputs"), &bindings, errors);
        modifiers.push(modifier.clone());
        if let Some(modifier) = modifier {
            layers.push(Layer {
                id: layer.id.clone(),
                modifier,
                latch: layer.mode == Some(LayerMode::Latch),
                inputs: bindings.iter().flatten().cloned().collect(),
            });
        }
        layer_sets.push((format!("{ptr}/inputs"), bindings));
    }
    check_layers(raw, &modifiers, &inputs, errors);
    let mut sets: Vec<(String, &[Option<Binding>])> = vec![("/inputs".to_string(), &inputs)];
    sets.extend(layer_sets.iter().map(|(p, s)| (p.clone(), s.as_slice())));
    check_cc14(&sets, errors);

    let outputs: Vec<Option<Output>> = raw.outputs.iter().flatten().enumerate().map(|(i, o)| compile_output(&format!("/outputs/{i}"), o, &ctx, errors)).collect();
    check_shared_to(&outputs, errors);

    let warnings = sets
        .iter()
        .flat_map(|(pointer, set)| set.iter().enumerate().filter_map(move |(i, b)| b.as_ref().map(|b| (format!("{pointer}/{i}"), b))))
        .find(|(_, b)| binds_jog_touch(b))
        .map(|(pointer, _)| LoadError { pointer, reason: "scratching is not supported: deck.N.jog.touch is never sent".into() })
        .into_iter()
        .collect();

    Some(Mapping {
        id: raw.id.clone(),
        name: raw.name.clone(),
        version: raw.version.clone(),
        v1_1,
        matcher: matcher?,
        init,
        reset,
        inputs: inputs.into_iter().flatten().collect(),
        layers,
        outputs: outputs.into_iter().flatten().collect(),
        state,
        blink_max_hz: raw.blink_max_hz.unwrap_or(8),
        warnings,
    })
}

fn is_jog_touch(path: &PathRef) -> bool {
    match path {
        PathRef::Engine(p) => p.starts_with("deck.") && p.ends_with(".jog.touch"),
        PathRef::Focused(suffix) => suffix == "jog.touch",
        _ => false,
    }
}

fn binds_jog_touch(b: &Binding) -> bool {
    match &b.action {
        Action::Button { path, long, .. } => is_jog_touch(path) || long.as_ref().is_some_and(|l| is_jog_touch(&l.path)),
        Action::Continuous { path, .. } | Action::Relative { path, .. } => is_jog_touch(path),
        Action::Command(_) => false,
    }
}

/// `focus`, `padModes`, `grid` and their defaults.
fn compile_state(raw: &RawMapping, errors: &mut Errors) -> StateSpec {
    let mut spec = StateSpec::default();
    if let Some(focus) = &raw.focus {
        spec.focus_decks = focus.decks.clone();
        match focus.default {
            Some(d) if !focus.decks.contains(&d) => errors.add("/focus/default", format!("deck {d} is not in focus.decks")),
            Some(d) => spec.focus_default = Some(d),
            None => spec.focus_default = focus.decks.first().copied(),
        }
    }
    if let Some(pads) = &raw.pad_modes {
        spec.pad_decks = pads.decks.clone();
        spec.modes = pads.modes.iter().filter_map(|m| pad_mode_index(m)).collect();
        spec.mode_default = match &pads.default {
            Some(m) if !pads.modes.contains(m) => {
                errors.add("/padModes/default", format!("{m:?} is not in padModes.modes"));
                None
            }
            Some(m) => pad_mode_index(m),
            None => spec.modes.first().copied(),
        };
    }
    spec.view = raw.grid.as_ref().map(|g| GridSize { rows: g.rows, columns: g.columns });
    spec
}

fn compile_match(raw: &RawMatch, errors: &mut Errors) -> Option<Matcher> {
    let mut regex = |pointer: &str, pattern: &str| match Regex::new(pattern) {
        Ok(r) => Some(r),
        Err(e) => {
            errors.add(pointer, format!("invalid regular expression: {e}"));
            None
        }
    };
    let input = regex("/match/midi/in", &raw.midi.input);
    let output = raw.midi.out.as_deref().map(|p| regex("/match/midi/out", p));
    let hex = |s: &str| u16::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or(0);
    Some(Matcher {
        input: input?,
        output: match output {
            Some(r) => Some(r?),
            None => None,
        },
        usb: raw.midi.usb.iter().flatten().map(|u| (hex(&u.vendor), hex(&u.product))).collect(),
        port_index: raw.midi.port_index,
        priority: raw.priority.unwrap_or(0),
    })
}

fn parse_in(pointer: &str, text: &str, errors: &mut Errors) -> Option<InMsg> {
    match InMsg::parse(text) {
        Ok(m) => Some(m),
        Err(e) => {
            errors.add(pointer, e);
            None
        }
    }
}

fn compile_sends(pointer: &str, sends: &[RawSend], errors: &mut Errors) -> Vec<MidiSend> {
    let mut out = Vec::new();
    for (i, send) in sends.iter().enumerate() {
        let ptr = format!("{pointer}/{i}");
        let to = match OutMsg::parse(&send.to) {
            Ok(m) => m,
            Err(e) => {
                errors.add(format!("{ptr}/to"), e);
                continue;
            }
        };
        let (vv, tt) = to.placeholders();
        if vv + tt > 1 {
            errors.add(format!("{ptr}/to"), "a sysex message has at most one vv or tt");
        } else if tt == 1 {
            errors.add(format!("{ptr}/to"), "tt needs an output with a text encoding");
        } else if to.rgb_tokens() != [0; 3] {
            errors.add(format!("{ptr}/to"), "rr gg bb need an output with an rgb colour");
        } else if (!to.is_sysex() || vv == 1) && send.value.is_none() {
            errors.add(&ptr, "value is required unless the message is fully literal");
        } else if to.is_sysex() && vv == 0 && send.value.is_some() {
            errors.add(format!("{ptr}/value"), "a literal sysex message takes no value");
        }
        out.push(MidiSend { to, value: send.value });
    }
    out
}

fn compile_set(pointer: &str, raws: &[RawInput], ctx: &Ctx, errors: &mut Errors) -> Vec<Option<Binding>> {
    raws.iter().enumerate().map(|(i, raw)| compile_input(&format!("{pointer}/{i}"), raw, ctx, errors)).collect()
}

/// The catalog entry (or mapping state entry) a path stands for, checked for 1.1 use and access.
fn compile_path(pointer: &str, text: &str, need: Need, ctx: &Ctx, errors: &mut Errors) -> Option<(PathRef, Control)> {
    let path = PathRef::parse(text);
    if path.needs_1_1() && !ctx.v1_1 {
        errors.add(pointer, format!("{text} needs schema 1.1"));
        return None;
    }
    let control = match &path {
        PathRef::Mapping(m) => mapping_control(pointer, text, *m, ctx, errors)?,
        PathRef::Focused(_) => {
            let Some(decks) = &ctx.focus else {
                errors.add(pointer, format!("{text} needs a top-level focus"));
                return None;
            };
            let found: Vec<Option<&Control>> = decks.iter().map(|d| path.representative(*d).and_then(|p| ctx.catalog.get(&p))).collect();
            match found.first().copied().flatten() {
                Some(first) if found.iter().all(|c| c.is_some_and(|c| c.ty == first.ty && c.access == first.access)) => first.clone(),
                _ => {
                    errors.add(pointer, format!("{text:?} is not in the control catalog for every focus deck"));
                    return None;
                }
            }
        }
        PathRef::View { kind, row, column, .. } => {
            let Some(grid) = ctx.grid else {
                errors.add(pointer, format!("{text} needs a top-level grid"));
                return None;
            };
            let rows_ok = matches!(kind, crate::state::ViewKind::Column) || *row <= grid.rows;
            let columns_ok = matches!(kind, crate::state::ViewKind::Row) || *column <= grid.columns;
            if !rows_ok || !columns_ok {
                errors.add(pointer, format!("{text} is outside the {}x{} grid view", grid.rows, grid.columns));
                return None;
            }
            match path.representative(1).and_then(|p| ctx.catalog.get(&p)) {
                Some(c) => c.clone(),
                None => {
                    errors.add(pointer, format!("{text:?} is not in the control catalog"));
                    return None;
                }
            }
        }
        PathRef::Engine(p) => match ctx.catalog.get(p) {
            Some(c) => c.clone(),
            None => {
                errors.add(pointer, format!("{text:?} is not in the control catalog"));
                return None;
            }
        },
    };
    match need {
        Need::Write if !control.access.writable() => {
            errors.add(pointer, format!("{text} is read-only"));
            None
        }
        Need::Read if !control.access.readable() => {
            errors.add(pointer, format!("{text} is write-only"));
            None
        }
        _ => Some((path, control)),
    }
}

fn mapping_control(pointer: &str, text: &str, path: MappingPath, ctx: &Ctx, errors: &mut Errors) -> Option<Control> {
    let control = |ty, access, range| Some(Control { ty, access, range, values: Vec::new(), default: None });
    let needs_focus = matches!(path, MappingPath::Focus | MappingPath::FocusCycle | MappingPath::DeckFocused(_) | MappingPath::PadMode(DeckSel::Focused));
    if needs_focus && ctx.focus.is_none() {
        errors.add(pointer, format!("{text} needs a top-level focus"));
        return None;
    }
    let needs_grid = matches!(path, MappingPath::Offset(_) | MappingPath::Move(_) | MappingPath::Page(_));
    if needs_grid && ctx.grid.is_none() {
        errors.add(pointer, format!("{text} needs a top-level grid"));
        return None;
    }
    match path {
        MappingPath::Focus => control(ControlType::Int, Access::Rw, Some((1.0, 4.0))),
        MappingPath::FocusCycle => control(ControlType::Trigger, Access::Wo, None),
        MappingPath::DeckFocused(_) | MappingPath::Page(_) => control(ControlType::Bool, Access::Ro, None),
        MappingPath::Offset(_) => control(ControlType::Int, Access::Rw, Some((0.0, 7.0))),
        MappingPath::Move(_) => control(ControlType::Relative, Access::Wo, None),
        MappingPath::PadMode(sel) => {
            let Some(decks) = &ctx.pad_decks else {
                errors.add(pointer, format!("{text} needs a top-level padModes"));
                return None;
            };
            if let DeckSel::Deck(d) = sel {
                if !decks.contains(&d) {
                    errors.add(pointer, format!("deck {d} is not in padModes.decks"));
                    return None;
                }
            }
            Some(Control { ty: ControlType::Enum, access: Access::Rw, range: None, values: ctx.modes.iter().map(|m| PAD_MODES[*m].to_string()).collect(), default: None })
        }
    }
}

fn compile_when(pointer: &str, raw: &RawWhen, ctx: &Ctx, errors: &mut Errors) -> Option<When> {
    let Some(decks) = &ctx.pad_decks else {
        errors.add(pointer, "when needs a top-level padModes");
        return None;
    };
    let deck = match &raw.deck {
        None => DeckSel::Focused,
        Some(RawDeckSel::Named(n)) if n == "focused" => DeckSel::Focused,
        Some(RawDeckSel::Named(n)) => {
            errors.add(format!("{pointer}/deck"), format!("unknown deck {n:?}"));
            return None;
        }
        Some(RawDeckSel::Deck(d)) if !decks.contains(d) => {
            errors.add(format!("{pointer}/deck"), format!("deck {d} is not in padModes.decks"));
            return None;
        }
        Some(RawDeckSel::Deck(d)) => DeckSel::Deck(*d),
    };
    if deck == DeckSel::Focused && ctx.focus.is_none() {
        errors.add(format!("{pointer}/deck"), "when on the focused deck needs a top-level focus");
        return None;
    }
    let names = match &raw.pad_mode {
        OneOrMany::One(m) => vec![m.clone()],
        OneOrMany::Many(ms) => ms.clone(),
    };
    let mut modes = Vec::new();
    for name in names {
        match pad_mode_index(&name).filter(|m| ctx.modes.contains(m)) {
            Some(m) => modes.push(m),
            None => errors.add(format!("{pointer}/padMode"), format!("{name:?} is not in padModes.modes")),
        }
    }
    Some(When { deck, modes })
}

/// A fixed `value` or `releaseValue` checked against the target type.
fn fixed_value(pointer: &str, control: &Control, value: &Value, errors: &mut Errors) -> Option<ControlValue> {
    let fixed = ControlValue::from_json(value);
    match (control.ty, &fixed) {
        (ControlType::Enum, Some(ControlValue::Text(v))) if control.values.contains(v) => fixed,
        (ControlType::Enum, _) => {
            errors.add(pointer, format!("value must be one of {:?}", control.values));
            None
        }
        (ControlType::Bool, Some(ControlValue::Bool(_))) => fixed,
        (ControlType::Bool, _) => {
            errors.add(pointer, "a bool control takes true or false");
            None
        }
        (ControlType::Float | ControlType::Int, Some(ControlValue::Number(n))) => {
            let (lo, hi) = control.range.unwrap_or((f64::MIN, f64::MAX));
            if *n < lo || *n > hi {
                errors.add(pointer, format!("{n} is outside the control's range {lo}..{hi}"));
            } else if control.ty == ControlType::Int && n.fract() != 0.0 {
                errors.add(pointer, "an int control takes a whole number");
            }
            fixed
        }
        (ControlType::Relative, Some(ControlValue::Number(n))) if *n != 0.0 => fixed,
        (ControlType::Float | ControlType::Int | ControlType::Relative, _) => {
            errors.add(pointer, "a numeric control takes a number (a relative one: not zero)");
            None
        }
        (ControlType::Trigger, _) => {
            errors.add(pointer, "a trigger takes no value");
            None
        }
    }
}

/// Type and access rules for a button-like write (`button`, `value`, `releaseValue`) on `control`.
fn button_action(pointer: &str, control: &Control, button: Option<ButtonMode>, value: Option<&Value>, release: Option<&Value>, errors: &mut Errors) -> ButtonAction {
    let mode = button.unwrap_or(ButtonMode::Momentary);
    if mode == ButtonMode::Toggle && (control.ty != ControlType::Bool || control.access != Access::Rw) {
        errors.add(format!("{pointer}/button"), "toggle needs a readable and writable bool control");
    }
    let needs_value = matches!(control.ty, ControlType::Enum | ControlType::Float | ControlType::Int | ControlType::Relative);
    let value = match value {
        Some(v) => fixed_value(&format!("{pointer}/value"), control, v, errors),
        None => {
            if needs_value {
                errors.add(pointer, "a button on an enum, float, int or relative control needs a value");
            }
            None
        }
    };
    let release_value = release.and_then(|v| {
        let ptr = format!("{pointer}/releaseValue");
        if mode != ButtonMode::Momentary {
            errors.add(&ptr, "releaseValue needs a momentary binding");
        } else if matches!(control.ty, ControlType::Bool | ControlType::Trigger | ControlType::Relative) {
            errors.add(&ptr, "releaseValue applies to enum, float and int controls");
        }
        fixed_value(&ptr, control, v, errors)
    });
    ButtonAction { ty: control.ty, button: mode, value, release_value }
}

fn reject(errors: &mut Errors, pointer: &str, field: &str, present: bool, why: &str) {
    if present {
        errors.add(format!("{pointer}/{field}"), format!("{field} does not apply to {why}"));
    }
}

fn compile_input(pointer: &str, raw: &RawInput, ctx: &Ctx, errors: &mut Errors) -> Option<Binding> {
    let on = parse_in(&format!("{pointer}/on"), &raw.on, errors);
    let when = raw.when.as_ref().and_then(|w| compile_when(&format!("{pointer}/when"), w, ctx, errors));
    if raw.when.is_some() && when.is_none() {
        return None;
    }
    let velocity = match &raw.velocity {
        None => None,
        Some(v) => Some(compile_velocity(&format!("{pointer}/velocity"), v, ctx, errors)?),
    };
    let action = if let Some(command) = &raw.command {
        Action::Command(compile_command(pointer, command, raw, on.as_ref()?, ctx, errors)?)
    } else {
        let text = raw.control.as_deref().unwrap_or("");
        let (path, control) = compile_path(&format!("{pointer}/control"), text, Need::Write, ctx, errors)?;
        compile_control_action(pointer, raw, on.as_ref()?, path, &control, ctx, errors)?
    };
    Some(Binding { on: on?, action, when, velocity, pointer: pointer.to_string() })
}

fn compile_velocity(pointer: &str, raw: &RawVelocity, ctx: &Ctx, errors: &mut Errors) -> Option<Velocity> {
    let (path, control) = compile_path(&format!("{pointer}/control"), &raw.control, Need::Write, ctx, errors)?;
    if control.ty != ControlType::Float {
        errors.add(format!("{pointer}/control"), "velocity writes a float control");
        return None;
    }
    let catalog_range = control.range.unwrap_or((0.0, 1.0));
    let range = match raw.range {
        Some([lo, hi]) => {
            if lo.min(hi) < catalog_range.0 || lo.max(hi) > catalog_range.1 {
                errors.add(format!("{pointer}/range"), format!("range is outside the control's range {}..{}", catalog_range.0, catalog_range.1));
            }
            if lo >= hi {
                errors.add(format!("{pointer}/range"), "range needs min < max");
            }
            (lo, hi)
        }
        None => catalog_range,
    };
    Some(Velocity { path, range, curve: raw.curve.unwrap_or_default() })
}

fn compile_control_action(pointer: &str, raw: &RawInput, on: &InMsg, path: PathRef, control: &Control, ctx: &Ctx, errors: &mut Errors) -> Option<Action> {
    let relative_mode = raw.mode.is_some_and(|m| m != EncoderMode::Absolute);
    // A fixed value on a numeric target makes the binding a button (1.1 pads on float, int and relative targets).
    let numeric_button = raw.value.is_some() && matches!(control.ty, ControlType::Float | ControlType::Int | ControlType::Relative);
    Some(match control.ty {
        ControlType::Relative if !numeric_button => {
            reject(errors, pointer, "button", raw.button.is_some(), "a relative encoder");
            reject(errors, pointer, "scale", raw.scale.is_some(), "a relative control");
            reject(errors, pointer, "takeover", raw.takeover.is_some(), "a relative control");
            reject(errors, pointer, "pickupThreshold", raw.pickup_threshold.is_some(), "a relative control");
            reject(errors, pointer, "longPress", raw.long_press.is_some(), "a relative control");
            reject(errors, pointer, "releaseValue", raw.release_value.is_some(), "a relative control");
            if !relative_mode {
                errors.add(format!("{pointer}/mode"), "a relative control needs relative-twos, relative-signed or relative-offset, or a button with a numeric value");
                return None;
            }
            if on.kind != InKind::Cc {
                errors.add(format!("{pointer}/on"), "relative modes need a 7-bit cc encoder");
            }
            Action::Relative { path, mode: raw.mode.unwrap_or(EncoderMode::RelativeTwos), sensitivity: raw.sensitivity.unwrap_or(1.0) }
        }
        ControlType::Float | ControlType::Int if !numeric_button => {
            reject(errors, pointer, "button", raw.button.is_some(), "a continuous control");
            reject(errors, pointer, "longPress", raw.long_press.is_some(), "a continuous control");
            reject(errors, pointer, "sensitivity", raw.sensitivity.is_some(), "an absolute control");
            reject(errors, pointer, "releaseValue", raw.release_value.is_some(), "a continuous control");
            if relative_mode {
                errors.add(format!("{pointer}/mode"), "a relative mode needs a relative control");
            }
            if matches!(on.kind, InKind::Note | InKind::Program) || matches!(&on.kind, InKind::Sysex(p) if !p.contains(&crate::message::SysexIn::Value)) {
                errors.add(format!("{pointer}/on"), "a button on a float or int control needs a value");
            }
            let pickup = raw.takeover == Some(Takeover::Pickup);
            if pickup && (control.ty != ControlType::Float || !control.access.readable()) {
                errors.add(format!("{pointer}/takeover"), "pickup needs a readable float control");
            }
            reject(errors, pointer, "pickupThreshold", raw.pickup_threshold.is_some() && !pickup, "takeover jump");
            Action::Continuous { path, c: continuous(pointer, raw, control, pickup, errors) }
        }
        _ => {
            reject(errors, pointer, "scale", raw.scale.is_some(), "a button");
            reject(errors, pointer, "takeover", raw.takeover.is_some(), "a button");
            reject(errors, pointer, "pickupThreshold", raw.pickup_threshold.is_some(), "a button");
            reject(errors, pointer, "sensitivity", raw.sensitivity.is_some(), "a button");
            if relative_mode {
                errors.add(format!("{pointer}/mode"), "a relative mode needs a relative control and no value");
            }
            let action = button_action(pointer, control, raw.button, raw.value.as_ref(), raw.release_value.as_ref(), errors);
            let long = raw.long_press.as_ref().and_then(|l| {
                let ptr = format!("{pointer}/longPress");
                let (path, target) = compile_path(&format!("{ptr}/control"), &l.control, Need::Write, ctx, errors)?;
                if matches!(target.ty, ControlType::Float | ControlType::Int | ControlType::Relative) {
                    errors.add(format!("{ptr}/control"), "a long press writes a bool, trigger or enum control");
                    return None;
                }
                Some(LongPress { ms: l.ms, path, action: button_action(&ptr, &target, l.button.or(Some(ButtonMode::Press)), l.value.as_ref(), None, errors) })
            });
            Action::Button { path, action, long }
        }
    })
}

fn compile_command(pointer: &str, id: &str, raw: &RawInput, on: &InMsg, ctx: &Ctx, errors: &mut Errors) -> Option<CommandBinding> {
    let commands = ctx.catalog.commands();
    let Some(spec) = commands.get(id) else {
        errors.add(format!("{pointer}/command"), format!("{id} is not in the command registry"));
        return None;
    };
    let refused: Vec<&str> = [(spec.read, "read"), (spec.job, "job"), (spec.heavy, "heavy"), (spec.paths, "paths")].iter().filter(|(on, _)| *on).map(|(_, why)| *why).collect();
    if !refused.is_empty() {
        errors.add(format!("{pointer}/command"), format!("{id} cannot be bound by a mapping ({})", refused.join(", ")));
        return None;
    }
    let params = raw.params.clone().unwrap_or_default();
    let mut from = Vec::new();
    for (key, value) in &params {
        if let Some(source) = value.get("$from").and_then(Value::as_str) {
            if source == "mapping.focus" && ctx.focus.is_none() {
                errors.add(format!("{pointer}/params/{key}"), "$from mapping.focus needs a top-level focus");
            }
            from.push(key.clone());
        }
    }
    let mut candidate = params.clone();
    if spec.momentary {
        if params.contains_key("action") {
            errors.add(format!("{pointer}/params/action"), "a momentary command gets its action from press and release");
        }
        candidate.insert("action".into(), Value::String("press".into()));
    }
    let delta = match &raw.delta {
        None => {
            if raw.mode.is_some_and(|m| m != EncoderMode::Absolute) {
                errors.add(format!("{pointer}/delta"), "a command on a relative encoder needs delta");
            }
            None
        }
        Some(d) => {
            let ptr = format!("{pointer}/delta");
            if spec.momentary {
                errors.add(&ptr, "a momentary command cannot take an encoder delta");
            }
            if params.contains_key(&d.param) {
                errors.add(format!("{pointer}/params/{}", d.param), "the delta param is set by the encoder");
            }
            if on.kind != InKind::Cc {
                errors.add(format!("{pointer}/on"), "relative modes need a 7-bit cc encoder");
            }
            let Some(numeric) = commands.numeric_param(spec, &d.param) else {
                errors.add(format!("{ptr}/param"), format!("{id} has no numeric param {:?}", d.param));
                return None;
            };
            from.push(d.param.clone());
            candidate.insert(d.param.clone(), Value::Null);
            Some(Delta { param: d.param.clone(), step: d.step.unwrap_or(1.0), numeric, mode: raw.mode.unwrap_or(EncoderMode::RelativeTwos), sensitivity: raw.sensitivity.unwrap_or(1.0) })
        }
    };
    reject(errors, pointer, "sensitivity", raw.sensitivity.is_some() && delta.is_none(), "a command without delta");
    for (p, reason) in commands.validate_params(spec, &Value::Object(candidate), &from) {
        errors.add(format!("{pointer}/params{p}"), reason);
    }
    Some(CommandBinding { id: id.to_string(), params, momentary: spec.momentary, booth: spec.booth, delta })
}

fn continuous(pointer: &str, raw: &RawInput, control: &Control, pickup: bool, errors: &mut Errors) -> Continuous {
    let catalog_range = control.range.unwrap_or((0.0, 1.0));
    let scale = raw.scale.as_ref();
    let range = match scale.and_then(|s| s.range) {
        Some([lo, hi]) => {
            if lo.min(hi) < catalog_range.0 || lo.max(hi) > catalog_range.1 {
                errors.add(format!("{pointer}/scale/range"), format!("range is outside the control's range {}..{}", catalog_range.0, catalog_range.1));
            }
            if lo >= hi {
                errors.add(format!("{pointer}/scale/range"), "range needs min < max");
            }
            (lo, hi)
        }
        None => catalog_range,
    };
    let curve = scale.and_then(|s| s.curve).unwrap_or_default();
    let deadzone = scale.and_then(|s| s.deadzone).unwrap_or(0.0);
    let centred = range.0 < 0.0 && range.1 > 0.0 || curve == Curve::Detent || control.default.as_ref().and_then(ControlValue::as_number).is_some_and(|d| ((range.0 + range.1) / 2.0 - d).abs() < 1e-9);
    let centre_value = scale.and_then(|s| s.center).or_else(|| control.default.as_ref().and_then(ControlValue::as_number).filter(|d| *d >= range.0.min(range.1) && *d <= range.0.max(range.1))).unwrap_or((range.0 + range.1) / 2.0);
    if scale.and_then(|s| s.center).is_some() && (centre_value < range.0.min(range.1) || centre_value > range.0.max(range.1)) {
        errors.add(format!("{pointer}/scale/center"), "center is outside the range");
    }
    Continuous {
        range,
        curve,
        invert: scale.and_then(|s| s.invert).unwrap_or(false),
        deadzone,
        neutral: if centred { Neutral::Centre } else { Neutral::Start },
        detent: scale.and_then(|s| s.detent).unwrap_or(0.04),
        centre: (centre_value - range.0) / (range.1 - range.0),
        round: control.ty == ControlType::Int,
        pickup: pickup.then(|| raw.pickup_threshold.unwrap_or(0.02)),
    }
}

/// Bindings that share a message are allowed only as `when` variants on one deck with disjoint modes.
fn when_variants(a: Option<&When>, b: Option<&When>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.deck == b.deck && !a.modes.iter().any(|m| b.modes.contains(m)),
        _ => false,
    }
}

fn check_shared_on(pointer: &str, set: &[Option<Binding>], errors: &mut Errors) {
    for (j, b) in set.iter().enumerate() {
        let Some(b) = b else { continue };
        for (i, a) in set[..j].iter().enumerate() {
            let Some(a) = a else { continue };
            if a.on.overlaps(&b.on) && !when_variants(a.when.as_ref(), b.when.as_ref()) {
                let why = if a.when.is_some() || b.when.is_some() { "shares the message of {p} without disjoint pad modes on one deck" } else { "binds the same message as {p}" };
                errors.add(format!("{pointer}/{j}/on"), why.replace("{p}", &format!("{pointer}/{i}/on")));
                break;
            }
        }
    }
}

fn check_shared_to(outputs: &[Option<Output>], errors: &mut Errors) {
    for (j, b) in outputs.iter().enumerate() {
        let Some(b) = b else { continue };
        for (i, a) in outputs[..j].iter().enumerate() {
            let Some(a) = a else { continue };
            // Outputs without `when` may share a message, each driven on its own (as in 1.0).
            let conditional = a.when.is_some() || b.when.is_some();
            if a.to == b.to && conditional && !when_variants(a.when.as_ref(), b.when.as_ref()) {
                errors.add(format!("/outputs/{j}/to"), format!("shares the message of /outputs/{i}/to without disjoint pad modes on one deck"));
                break;
            }
        }
    }
}
fn check_layers(raw: &RawMapping, modifiers: &[Option<InMsg>], inputs: &[Option<Binding>], errors: &mut Errors) {
    let layers = raw.layers.as_deref().unwrap_or(&[]);
    for (j, layer) in layers.iter().enumerate() {
        if let Some(i) = layers[..j].iter().position(|l| l.id == layer.id) {
            errors.add(format!("/layers/{j}/id"), format!("duplicates the layer id at /layers/{i}/id"));
        }
        let Some(modifier) = &modifiers[j] else { continue };
        if let Some(i) = modifiers[..j].iter().position(|m| m.as_ref().is_some_and(|m| m.overlaps(modifier))) {
            errors.add(format!("/layers/{j}/on"), format!("the same modifier as /layers/{i}/on"));
        }
        if let Some(i) = inputs.iter().position(|b| b.as_ref().is_some_and(|b| b.on.overlaps(modifier))) {
            errors.add(format!("/layers/{j}/on"), format!("the modifier is also bound at /inputs/{i}/on"));
        }
    }
}

/// A `cc14` on `n` reserves CC `n` and CC `n + 32`: no plain `cc` binding may use them.
fn check_cc14(sets: &[(String, &[Option<Binding>])], errors: &mut Errors) {
    let mut all: Vec<(String, &InMsg)> = Vec::new();
    for (pointer, set) in sets {
        for (i, b) in set.iter().enumerate() {
            if let Some(b) = b {
                all.push((format!("{pointer}/{i}/on"), &b.on));
            }
        }
    }
    for (cc_ptr, cc) in all.iter().filter(|(_, m)| m.kind == InKind::Cc) {
        for (c14_ptr, c14) in all.iter().filter(|(_, m)| m.kind == InKind::Cc14) {
            if cc.channel.overlaps(c14.channel) && (cc.number == c14.number || cc.number == c14.number + 32) {
                errors.add(cc_ptr, format!("cc {} is reserved by the cc14 at {c14_ptr}", cc.number));
            }
        }
    }
}


/// The keys a `values` or `color` map may use for a state: `true`/`false` or the enum's values.
fn state_keys(control: &Control) -> Option<Vec<String>> {
    match control.ty {
        ControlType::Bool => Some(vec!["true".into(), "false".into()]),
        ControlType::Enum => Some(control.values.clone()),
        _ => None,
    }
}

/// Map keys must be states; without `otherwise` every state needs a key.
fn check_keys<'a>(pointer: &str, keys: impl Iterator<Item = &'a String>, expected: &[String], otherwise: bool, errors: &mut Errors) {
    let keys: HashSet<&String> = keys.collect();
    if let Some(k) = keys.iter().find(|k| !expected.contains(k)) {
        errors.add(pointer, format!("{k:?} is not a state of the target (one of {expected:?})"));
    }
    if !otherwise {
        if let Some(missing) = expected.iter().find(|e| !keys.contains(e)) {
            errors.add(pointer, format!("no key for {missing:?} and no otherwise"));
        }
    }
}

fn compile_color(pointer: &str, raw: &RawColor, control: &Control, to: &OutMsg, ctx: &Ctx, errors: &mut Errors) -> Option<ColorEncoding> {
    let Some(palette) = ctx.palettes.get(&raw.palette) else {
        errors.add(format!("{pointer}/palette"), format!("no palette {:?}", raw.palette));
        return None;
    };
    let Some(expected) = state_keys(control) else {
        errors.add(pointer, "color needs a bool or enum state");
        return None;
    };
    check_keys(&format!("{pointer}/map"), raw.map.keys(), &expected, raw.otherwise.is_some(), errors);
    let (vv, tt) = to.placeholders();
    let rgb = to.rgb_tokens();
    let (flash, pulse) = match palette {
        Palette::Index { flash, pulse, .. } => {
            if !to.has_value_byte() || rgb != [0; 3] {
                errors.add(format!("{pointer}/palette"), "an index palette needs a message with a value byte (note-on, cc or vv)");
            }
            (*flash, *pulse)
        }
        Palette::Rgb { .. } => {
            if !to.is_sysex() || rgb != [1; 3] || vv + tt > 0 {
                errors.add(format!("{pointer}/palette"), "an rgb palette needs a sysex message with exactly one each of rr, gg and bb and no vv or tt");
            }
            (None, None)
        }
    };
    let native_to = matches!(to.kind, OutKind::NoteOn | OutKind::Cc);
    let mut spec = |ptr: String, given: &RawColorSpec| -> Option<ColorSpec> {
        let (name, blink) = match given {
            RawColorSpec::Name(n) => (n, None),
            RawColorSpec::Blink { color, blink } => (color, Some(*blink)),
        };
        let natively = match blink {
            Some(Blink::Flash) => flash.is_some(),
            Some(Blink::Pulse) => pulse.is_some(),
            None => false,
        };
        if natively && !native_to {
            errors.add(&ptr, "native blink needs a note-on or cc message");
        }
        match palette.paint(name) {
            Some(paint) => Some(ColorSpec { paint, blink }),
            None => {
                errors.add(ptr, format!("palette {:?} has no colour {name:?}", raw.palette));
                None
            }
        }
    };
    let map = raw.map.iter().filter_map(|(k, v)| spec(format!("{pointer}/map/{k}"), v).map(|s| (k.clone(), s))).collect();
    let otherwise = raw.otherwise.as_ref().and_then(|o| spec(format!("{pointer}/otherwise"), o));
    Some(ColorEncoding {
        map,
        otherwise,
        off: palette.paint("off")?,
        native_flash: flash.filter(|_| native_to),
        native_pulse: pulse.filter(|_| native_to),
    })
}

fn compile_output(pointer: &str, raw: &RawOutput, ctx: &Ctx, errors: &mut Errors) -> Option<Output> {
    let to = match OutMsg::parse(&raw.to) {
        Ok(m) => m,
        Err(e) => {
            errors.add(format!("{pointer}/to"), e);
            return None;
        }
    };
    let (state, control) = compile_path(&format!("{pointer}/state"), &raw.state, Need::Read, ctx, errors)?;
    let when = raw.when.as_ref().and_then(|w| compile_when(&format!("{pointer}/when"), w, ctx, errors));
    if raw.when.is_some() && when.is_none() {
        return None;
    }
    let (vv, tt) = to.placeholders();
    if vv + tt > 1 {
        errors.add(format!("{pointer}/to"), "a sysex message has at most one vv or tt");
    }
    let encoding = if let Some(values) = &raw.values {
        let Some(expected) = state_keys(&control) else {
            errors.add(format!("{pointer}/values"), "values needs a bool or enum state");
            return None;
        };
        check_keys(&format!("{pointer}/values"), values.keys(), &expected, raw.otherwise.is_some(), errors);
        Encoding::Values { map: values.clone(), otherwise: raw.otherwise }
    } else if let Some(scale) = &raw.scale {
        if !matches!(control.ty, ControlType::Float | ControlType::Int) {
            errors.add(format!("{pointer}/scale"), "scale needs a float or int state");
        }
        let (lo, hi) = control.range.unwrap_or((f64::MIN, f64::MAX));
        if scale.input.iter().any(|v| *v < lo || *v > hi) {
            errors.add(format!("{pointer}/scale/in"), format!("in is outside the state's range {lo}..{hi}"));
        }
        if scale.input[0] == scale.input[1] {
            errors.add(format!("{pointer}/scale/in"), "in must span a distance");
        }
        if matches!(scale.curve, Some(Curve::Detent)) {
            errors.add(format!("{pointer}/scale/curve"), "detent applies to inputs only");
        }
        Encoding::Scale { input: (scale.input[0], scale.input[1]), output: (scale.out[0], scale.out[1]), curve: scale.curve.unwrap_or_default() }
    } else if let Some(text) = &raw.text {
        let numeric = matches!(control.ty, ControlType::Float | ControlType::Int);
        if (text.format == TextFormat::Text) == numeric {
            errors.add(format!("{pointer}/text/format"), if numeric { "a numeric state needs a decimal or integer format" } else { "only enum states use the text format" });
        }
        Encoding::Text { format: text.format, width: text.width }
    } else if let Some(color) = &raw.color {
        Encoding::Color(compile_color(&format!("{pointer}/color"), color, &control, &to, ctx, errors)?)
    } else {
        errors.add(pointer, "an output needs values, scale, text or color");
        return None;
    };
    let rgb = to.rgb_tokens() != [0; 3];
    match (&encoding, &to.kind) {
        (Encoding::Color(_), _) => {}
        (_, _) if rgb => errors.add(format!("{pointer}/to"), "rr gg bb need an rgb colour output"),
        (Encoding::Text { .. }, OutKind::Sysex(_)) if tt == 0 => errors.add(format!("{pointer}/to"), "a text output needs tt in a sysex message"),
        (Encoding::Text { .. }, kind) if !matches!(kind, OutKind::Sysex(_)) => errors.add(format!("{pointer}/to"), "a text output needs a sysex message"),
        (Encoding::Values { .. } | Encoding::Scale { .. }, _) if tt > 0 => errors.add(format!("{pointer}/to"), "tt needs a text output"),
        (Encoding::Values { .. } | Encoding::Scale { .. }, OutKind::Sysex(_)) if vv == 0 => errors.add(format!("{pointer}/to"), "a sysex output needs vv for the value"),
        _ => {}
    }
    if matches!(encoding, Encoding::Color(_)) && tt > 0 {
        errors.add(format!("{pointer}/to"), "tt needs a text output");
    }
    Some(Output { state, to, encoding, max_rate_hz: raw.max_rate_hz.unwrap_or(30), when })
}
