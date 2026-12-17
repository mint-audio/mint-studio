//! Parsing and loader-time validation of mapping files (`docs/controller-mapping.md`, "Validation").

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::OnceLock;

use regex::Regex;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

use crate::catalog::{Access, Catalog, Control, ControlType};
use crate::curve::Curve;
use crate::message::{InKind, InMsg, OutKind, OutMsg};
use crate::value::ControlValue;

const MAX_FILE_BYTES: usize = 1 << 20;
const SCHEMA: &str = include_str!("../../../schemas/mapping.schema.json");

/// One validation failure: a JSON pointer into the file and a reason.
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
    pub default: bool,
}

#[derive(Clone, Debug)]
pub struct LongPress {
    pub ms: u64,
    pub control: String,
    pub action: ButtonAction,
}

#[derive(Clone, Debug)]
pub enum Action {
    Continuous(Continuous),
    Relative { mode: EncoderMode, sensitivity: f64 },
    Button { action: ButtonAction, long: Option<LongPress> },
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub on: InMsg,
    pub control: String,
    pub action: Action,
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

#[derive(Clone, Debug)]
pub enum Encoding {
    Values(HashMap<String, u8>),
    Scale { input: (f64, f64), output: (u8, u8), curve: Curve },
    Text { format: TextFormat, width: usize },
}

#[derive(Clone, Debug)]
pub struct Output {
    pub state: String,
    pub to: OutMsg,
    pub encoding: Encoding,
    pub max_rate_hz: u32,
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
    pub matcher: Matcher,
    pub init: Vec<MidiSend>,
    pub reset: Vec<MidiSend>,
    pub inputs: Vec<Binding>,
    pub layers: Vec<Layer>,
    pub outputs: Vec<Output>,
}

#[derive(Deserialize)]
struct RawMapping {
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
struct RawInput {
    on: String,
    control: String,
    value: Option<Value>,
    button: Option<ButtonMode>,
    mode: Option<EncoderMode>,
    scale: Option<RawScale>,
    sensitivity: Option<f64>,
    takeover: Option<Takeover>,
    #[serde(rename = "pickupThreshold")]
    pickup_threshold: Option<f64>,
    #[serde(rename = "longPress")]
    long_press: Option<RawLong>,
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
struct RawOutput {
    state: String,
    to: String,
    values: Option<HashMap<String, u8>>,
    scale: Option<RawOutScale>,
    text: Option<RawText>,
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

fn compile(raw: &RawMapping, catalog: &Catalog, errors: &mut Errors) -> Option<Mapping> {
    let matcher = compile_match(&raw.matcher, errors);
    let init = compile_sends("/init", raw.init.as_deref().unwrap_or(&[]), errors);
    let reset = compile_sends("/reset", raw.reset.as_deref().unwrap_or(&[]), errors);

    let inputs = compile_set("/inputs", &raw.inputs, catalog, errors);
    check_duplicates("/inputs", &inputs, errors);

    let mut layers = Vec::new();
    let mut layer_sets: Vec<(String, Vec<Option<Binding>>)> = Vec::new();
    let mut modifiers: Vec<Option<InMsg>> = Vec::new();
    for (i, layer) in raw.layers.iter().flatten().enumerate() {
        let ptr = format!("/layers/{i}");
        let modifier = parse_in(&format!("{ptr}/on"), &layer.on, errors);
        let bindings = compile_set(&format!("{ptr}/inputs"), &layer.inputs, catalog, errors);
        check_duplicates(&format!("{ptr}/inputs"), &bindings, errors);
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

    let outputs = raw.outputs.iter().flatten().enumerate().filter_map(|(i, o)| compile_output(&format!("/outputs/{i}"), o, catalog, errors)).collect();

    Some(Mapping {
        id: raw.id.clone(),
        name: raw.name.clone(),
        version: raw.version.clone(),
        matcher: matcher?,
        init,
        reset,
        inputs: inputs.into_iter().flatten().collect(),
        layers,
        outputs,
    })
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
        } else if (!to.is_sysex() || vv == 1) && send.value.is_none() {
            errors.add(&ptr, "value is required unless the message is fully literal");
        } else if to.is_sysex() && vv == 0 && send.value.is_some() {
            errors.add(format!("{ptr}/value"), "a literal sysex message takes no value");
        }
        out.push(MidiSend { to, value: send.value });
    }
    out
}

fn fixed(value: &Value) -> Option<ControlValue> {
    ControlValue::from_json(value)
}

fn compile_set(pointer: &str, raws: &[RawInput], catalog: &Catalog, errors: &mut Errors) -> Vec<Option<Binding>> {
    raws.iter().enumerate().map(|(i, raw)| compile_input(&format!("{pointer}/{i}"), raw, catalog, errors)).collect()
}

fn writable<'a>(pointer: &str, path: &str, catalog: &'a Catalog, errors: &mut Errors) -> Option<&'a Control> {
    match catalog.get(path) {
        None => {
            errors.add(pointer, format!("{path:?} is not in the control catalog"));
            None
        }
        Some(c) if !c.access.writable() => {
            errors.add(pointer, format!("{path} is read-only"));
            None
        }
        Some(c) => Some(c),
    }
}

/// Type and access rules for a button-like write (`button`, `value`) on `control`.
fn button_action(pointer: &str, control: &Control, button: Option<ButtonMode>, value: Option<&Value>, errors: &mut Errors) -> ButtonAction {
    let mode = button.unwrap_or(ButtonMode::Momentary);
    if mode == ButtonMode::Toggle && (control.ty != ControlType::Bool || control.access != Access::Rw) {
        errors.add(format!("{pointer}/button"), "toggle needs a readable and writable bool control");
    }
    let fixed_value = value.and_then(fixed);
    match control.ty {
        ControlType::Enum => match &fixed_value {
            Some(ControlValue::Text(v)) if control.values.contains(v) => {}
            Some(_) => errors.add(format!("{pointer}/value"), format!("value must be one of {:?}", control.values)),
            None => errors.add(pointer, "an enum control needs a value"),
        },
        ControlType::Bool => {
            if value.is_some() && !matches!(fixed_value, Some(ControlValue::Bool(_))) {
                errors.add(format!("{pointer}/value"), "a bool control takes true or false");
            }
        }
        _ => {
            if value.is_some() {
                errors.add(format!("{pointer}/value"), "a trigger takes no value");
            }
        }
    }
    ButtonAction { ty: control.ty, button: mode, value: fixed_value, default: button.is_none() }
}

fn reject(errors: &mut Errors, pointer: &str, field: &str, present: bool, why: &str) {
    if present {
        errors.add(format!("{pointer}/{field}"), format!("{field} does not apply to {why}"));
    }
}

fn compile_input(pointer: &str, raw: &RawInput, catalog: &Catalog, errors: &mut Errors) -> Option<Binding> {
    let on = parse_in(&format!("{pointer}/on"), &raw.on, errors);
    let control = writable(&format!("{pointer}/control"), &raw.control, catalog, errors);
    let (on, control) = (on?, control?);
    let action = match control.ty {
        ControlType::Relative => {
            reject(errors, pointer, "button", raw.button.is_some(), "a relative control");
            reject(errors, pointer, "value", raw.value.is_some(), "a relative control");
            reject(errors, pointer, "scale", raw.scale.is_some(), "a relative control");
            reject(errors, pointer, "takeover", raw.takeover.is_some(), "a relative control");
            reject(errors, pointer, "pickupThreshold", raw.pickup_threshold.is_some(), "a relative control");
            reject(errors, pointer, "longPress", raw.long_press.is_some(), "a relative control");
            match raw.mode {
                None | Some(EncoderMode::Absolute) => {
                    errors.add(format!("{pointer}/mode"), "a relative control needs relative-twos, relative-signed or relative-offset");
                    return None;
                }
                Some(mode) => {
                    if on.kind != InKind::Cc {
                        errors.add(format!("{pointer}/on"), "relative modes need a 7-bit cc encoder");
                    }
                    Action::Relative { mode, sensitivity: raw.sensitivity.unwrap_or(1.0) }
                }
            }
        }
        ControlType::Float | ControlType::Int => {
            reject(errors, pointer, "button", raw.button.is_some(), "a continuous control");
            reject(errors, pointer, "value", raw.value.is_some(), "a continuous control");
            reject(errors, pointer, "longPress", raw.long_press.is_some(), "a continuous control");
            reject(errors, pointer, "sensitivity", raw.sensitivity.is_some(), "an absolute control");
            if raw.mode.is_some_and(|m| m != EncoderMode::Absolute) {
                errors.add(format!("{pointer}/mode"), "a relative mode needs a relative control");
            }
            if matches!(on.kind, InKind::Note | InKind::Program) || matches!(&on.kind, InKind::Sysex(p) if !p.contains(&crate::message::SysexIn::Value)) {
                errors.add(format!("{pointer}/on"), "a continuous control needs a message that carries a value");
            }
            let pickup = raw.takeover == Some(Takeover::Pickup);
            if pickup && (control.ty != ControlType::Float || !control.access.readable()) {
                errors.add(format!("{pointer}/takeover"), "pickup needs a readable float control");
            }
            reject(errors, pointer, "pickupThreshold", raw.pickup_threshold.is_some() && !pickup, "takeover jump");
            Action::Continuous(continuous(pointer, raw, control, pickup, errors))
        }
        ControlType::Bool | ControlType::Trigger | ControlType::Enum => {
            reject(errors, pointer, "scale", raw.scale.is_some(), "a button control");
            reject(errors, pointer, "takeover", raw.takeover.is_some(), "a button control");
            reject(errors, pointer, "pickupThreshold", raw.pickup_threshold.is_some(), "a button control");
            reject(errors, pointer, "sensitivity", raw.sensitivity.is_some(), "a button control");
            if raw.mode.is_some_and(|m| m != EncoderMode::Absolute) {
                errors.add(format!("{pointer}/mode"), "a relative mode needs a relative control");
            }
            let action = button_action(pointer, control, raw.button, raw.value.as_ref(), errors);
            let long = raw.long_press.as_ref().and_then(|l| {
                let ptr = format!("{pointer}/longPress");
                let target = writable(&format!("{ptr}/control"), &l.control, catalog, errors)?;
                if matches!(target.ty, ControlType::Float | ControlType::Int | ControlType::Relative) {
                    errors.add(format!("{ptr}/control"), "a long press writes a bool, trigger or enum control");
                    return None;
                }
                Some(LongPress { ms: l.ms, control: l.control.clone(), action: button_action(&ptr, target, l.button.or(Some(ButtonMode::Press)), l.value.as_ref(), errors) })
            });
            Action::Button { action, long }
        }
    };
    Some(Binding { on, control: raw.control.clone(), action })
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

fn check_duplicates(pointer: &str, set: &[Option<Binding>], errors: &mut Errors) {
    for (j, b) in set.iter().enumerate() {
        let Some(b) = b else { continue };
        for (i, a) in set[..j].iter().enumerate() {
            if a.as_ref().is_some_and(|a| a.on.overlaps(&b.on)) {
                errors.add(format!("{pointer}/{j}/on"), format!("binds the same message as {pointer}/{i}/on"));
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

fn compile_output(pointer: &str, raw: &RawOutput, catalog: &Catalog, errors: &mut Errors) -> Option<Output> {
    let to = match OutMsg::parse(&raw.to) {
        Ok(m) => m,
        Err(e) => {
            errors.add(format!("{pointer}/to"), e);
            return None;
        }
    };
    let control = match catalog.get(&raw.state) {
        None => {
            errors.add(format!("{pointer}/state"), format!("{:?} is not in the control catalog", raw.state));
            return None;
        }
        Some(c) if !c.access.readable() => {
            errors.add(format!("{pointer}/state"), format!("{} is write-only", raw.state));
            return None;
        }
        Some(c) => c,
    };
    let (vv, tt) = to.placeholders();
    if vv + tt > 1 {
        errors.add(format!("{pointer}/to"), "a sysex message has at most one vv or tt");
    }
    let encoding = if let Some(values) = &raw.values {
        let expected: Vec<String> = match control.ty {
            ControlType::Bool => vec!["true".into(), "false".into()],
            ControlType::Enum => control.values.clone(),
            _ => {
                errors.add(format!("{pointer}/values"), "values needs a bool or enum state");
                return None;
            }
        };
        let mut keys: Vec<&String> = values.keys().collect();
        keys.sort();
        let mut want: Vec<&String> = expected.iter().collect();
        want.sort();
        if keys != want {
            errors.add(format!("{pointer}/values"), format!("keys must be exactly {expected:?}"));
        }
        Encoding::Values(values.clone())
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
    } else {
        errors.add(pointer, "an output needs values, scale or text");
        return None;
    };
    match (&encoding, &to.kind) {
        (Encoding::Text { .. }, OutKind::Sysex(_)) if tt == 0 => errors.add(format!("{pointer}/to"), "a text output needs tt in a sysex message"),
        (Encoding::Text { .. }, kind) if !matches!(kind, OutKind::Sysex(_)) => errors.add(format!("{pointer}/to"), "a text output needs a sysex message"),
        (Encoding::Values(_) | Encoding::Scale { .. }, _) if tt > 0 => errors.add(format!("{pointer}/to"), "tt needs a text output"),
        (Encoding::Values(_) | Encoding::Scale { .. }, OutKind::Sysex(_)) if vv == 0 => errors.add(format!("{pointer}/to"), "a sysex output needs vv for the value"),
        _ => {}
    }
    Some(Output { state: raw.state.clone(), to, encoding, max_rate_hz: raw.max_rate_hz.unwrap_or(30) })
}
