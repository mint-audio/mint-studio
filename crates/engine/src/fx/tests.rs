//! Every built-in unit against the rules of docs/engine-protocol.md (Effects) and the engine's real-time rules.
use super::*;
use crate::protocol::ParamUnit;

const RATE: u32 = 48_000;

fn context(beat_frames: f32, beat: f64) -> FxContext {
    FxContext { rate: RATE as f32, beat_frames, beat }
}

/// A repeatable full-scale noise.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Runs a unit for `frames` frames of `input`, with the beat moving at `beat_frames` frames per beat.
fn run(unit: &mut dyn Effect, beat_frames: f32, from: usize, frames: usize, mut input: impl FnMut(usize) -> [f32; 2]) -> Vec<[f32; 2]> {
    (from..from + frames).map(|i| unit.process(input(i), &context(beat_frames, i as f64 / beat_frames as f64))).collect()
}

fn ids() -> Vec<String> {
    Registry::new().catalog().into_iter().map(|info| info.id.as_str().to_owned()).collect()
}

#[test]
fn the_catalog_lists_the_built_in_units_as_the_contract_does() {
    let catalog = Registry::new().catalog();
    assert_eq!(ids(), ["echo", "delay", "reverb", "flanger", "phaser", "bitcrush", "gate", "filter-sweep"]);
    let release: Vec<bool> = catalog.iter().map(|info| info.release).collect();
    assert_eq!(release, [true, true, true, false, false, false, false, false]);
    let find = |id: &str, index: usize| catalog.iter().find(|info| info.id.as_str() == id).unwrap().params[index].clone();
    let time = find("delay", 0);
    assert_eq!(time.steps.as_deref(), Some(&[0.0625, 0.125, 0.25, 0.5, 0.75, 1.0, 2.0, 4.0][..]));
    assert!(time.beat_synced && time.scale == ParamScale::Steps && time.unit == ParamUnit::Beats && time.min == 0.0625 && time.max == 4.0);
    let downsample = find("bitcrush", 1);
    assert!(downsample.scale == ParamScale::Log && downsample.unit == ParamUnit::Times && (downsample.min, downsample.max) == (1.0, 32.0));
    let rate = find("flanger", 0);
    assert!(rate.scale == ParamScale::Log && rate.unit == ParamUnit::Hz && !rate.beat_synced && (rate.min, rate.max) == (0.05, 5.0));
    assert_eq!(find("echo", 1).max, 0.92);
    assert_eq!(find("phaser", 0).steps.as_deref(), Some(&[0.5, 1.0, 2.0, 4.0, 8.0, 16.0][..]));
    assert_eq!(find("gate", 0).steps.as_deref(), Some(&[0.0625, 0.125, 0.25, 0.5, 1.0][..]));
    assert_eq!(find("filter-sweep", 0).steps.as_deref(), Some(&[1.0, 2.0, 4.0, 8.0, 16.0][..]));
    assert_eq!(find("bitcrush", 0).max, 16.0);
    for info in &catalog {
        assert!(info.params.len() <= 8 && info.params.iter().enumerate().all(|(at, param)| param.index.get() as usize == at + 1), "{}", info.id.as_str());
        let synced: Vec<bool> = info.params.iter().map(|param| param.beat_synced).collect();
        let wanted = matches!(info.id.as_str(), "echo" | "delay" | "phaser" | "gate" | "filter-sweep");
        assert_eq!(synced.first() == Some(&true), wanted, "{}", info.id.as_str());
    }
}

#[test]
fn wire_values_map_as_the_contract_says() {
    let linear = Spec { name: "x", unit: ParamUnit::None, range: Range::Linear(0.0, 0.92), default: 0.5, beat_synced: false };
    assert!((linear.value(0.5) - 0.46).abs() < 1e-6);
    let log = Spec { name: "x", unit: ParamUnit::Times, range: Range::Log(1.0, 32.0), default: 0.5, beat_synced: false };
    assert!((log.value(0.4) - 4.0).abs() < 1e-4);
    let steps = Spec { name: "x", unit: ParamUnit::Beats, range: Range::Steps(&[1.0, 2.0, 4.0]), default: 0.5, beat_synced: true };
    assert_eq!([0.0, 0.33, 0.34, 0.99, 1.0].map(|v| steps.value(v)), [1.0, 1.0, 2.0, 4.0, 4.0]);
}

#[test]
fn a_registry_makes_units_by_id_and_takes_new_ones() {
    let mut registry = Registry::new();
    assert!(registry.create("reverb", RATE).is_some() && registry.create("nope", RATE).is_none());
    let mut info = registry.info("flanger").unwrap().clone();
    info.id = FxUnitId::try_from("nope".to_owned()).unwrap();
    registry.register(info.clone(), units::BUILT_IN[3].make);
    assert!(registry.create("nope", RATE).is_some());
    assert_eq!(registry.catalog().last().unwrap().id.as_str(), "nope");
    registry.register(info, units::BUILT_IN[3].make);
    assert_eq!(registry.catalog().len(), 9, "registering an id again replaces it");
}

#[test]
fn an_echo_repeats_an_impulse_one_division_later_and_follows_the_tempo() {
    for beat_frames in [24_000.0, 16_000.0] {
        let mut echo = Registry::new().create("echo", RATE).unwrap();
        echo.set_param(0, 0.45);
        echo.set_param(1, 0.5);
        echo.reset();
        let heard = run(echo.as_mut(), beat_frames, 0, 30_000, |i| if i == 0 { [1.0; 2] } else { [0.0; 2] });
        let peak = heard.iter().enumerate().skip(100).fold((0, 0.0f32), |best, (i, v)| if v[0].abs() > best.1 { (i, v[0].abs()) } else { best });
        let wanted = (beat_frames / 2.0) as usize;
        assert!(peak.0.abs_diff(wanted) < 3 && peak.1 > 0.5, "the echo came at {} with {}, not at {wanted}", peak.0, peak.1);
    }
}

#[test]
fn a_ping_pong_delay_crosses_each_repeat_to_the_other_side() {
    let mut delay = Registry::new().create("delay", RATE).unwrap();
    delay.set_param(0, 0.3); // a quarter beat
    delay.set_param(1, 0.5);
    delay.set_param(2, 1.0);
    delay.reset();
    let heard = run(delay.as_mut(), 24_000.0, 0, 20_000, |i| if i == 0 { [1.0, 0.0] } else { [0.0; 2] });
    let loudest = |side: usize, from: usize, to: usize| (from..to).max_by(|a, b| heard[*a][side].abs().total_cmp(&heard[*b][side].abs())).unwrap();
    assert_eq!(loudest(0, 1, 9_000), 6_000, "the first repeat is on the left one delay later");
    assert!(heard[6_000][1].abs() < 1e-6);
    assert_eq!(loudest(1, 6_100, 15_000), 12_000, "the second crosses to the right");
    assert!(heard[12_000][0].abs() < 1e-6);
}

#[test]
fn a_gate_closes_for_the_rest_of_each_period_on_the_beat() {
    let mut gate = Registry::new().create("gate", RATE).unwrap();
    gate.set_param(0, 0.9); // one beat
    gate.set_param(1, 0.5);
    gate.set_param(2, 1.0);
    gate.reset();
    let heard = run(gate.as_mut(), 12_000.0, 0, 48_000, |_| [0.5; 2]);
    for beat in 1..4 {
        let start = beat * 12_000;
        assert!((heard[start + 5_000][0] - 0.5).abs() < 1e-3, "open in the first half of beat {beat}");
        assert!(heard[start + 11_000][0].abs() < 1e-3, "closed in the second half of beat {beat}");
        let edge = (start + 6_000 - 10..start + 6_000 + 200).map(|i| (heard[i][0] - heard[i - 1][0]).abs()).fold(0.0, f32::max);
        assert!(edge < 0.02, "the gate closes without a click ({edge} per frame)");
    }
}

#[test]
fn a_filter_sweep_darkens_halfway_through_its_period() {
    let mut sweep = Registry::new().create("filter-sweep", RATE).unwrap();
    sweep.set_param(0, 0.0); // one beat
    sweep.set_param(1, 1.0);
    sweep.reset();
    let mut noise = Noise(7);
    let heard = run(sweep.as_mut(), 24_000.0, 0, 48_000, |_| [noise.next(); 2]);
    let energy = |from: usize| heard[from..from + 2_000].iter().map(|f| f[0] * f[0]).sum::<f32>();
    assert!(energy(11_000) < energy(23_000) * 0.05, "the middle of the sweep is dark and its end open");
}

#[test]
fn every_unit_stays_bounded_at_extreme_parameters() {
    let registry = Registry::new();
    for id in ids() {
        let params = registry.info(&id).unwrap().params.len();
        for corner in 0..1u32 << params {
            for beat_frames in [6_000.0, 144_000.0] {
                let mut unit = registry.create(&id, RATE).unwrap();
                for param in 0..params {
                    unit.set_param(param, (corner >> param & 1) as f32);
                }
                unit.reset();
                let mut noise = Noise(corner + 1);
                let heard = run(unit.as_mut(), beat_frames, 0, RATE as usize / 2, |i| if i % 4_000 < 2_000 { [noise.next(), noise.next()] } else { [1.0, -1.0] });
                let loudest = heard.iter().flatten().fold(0.0f32, |m, s| m.max(s.abs()));
                assert!(heard.iter().flatten().all(|s| s.is_finite() && !s.is_subnormal()), "{id} corner {corner:b}");
                assert!(loudest < 40.0, "{id} at corner {corner:b} reached {loudest}");
            }
        }
    }
}

#[test]
fn silence_in_gives_exact_silence_out_after_the_tail() {
    let registry = Registry::new();
    for id in ids() {
        let mut unit = registry.create(&id, RATE).unwrap();
        let mut noise = Noise(3);
        run(unit.as_mut(), 24_000.0, 0, RATE as usize / 4, |_| [noise.next(), noise.next()]);
        let tail = run(unit.as_mut(), 24_000.0, RATE as usize / 4, RATE as usize * 40, |_| [0.0; 2]);
        assert!(tail.iter().flatten().all(|s| !s.is_subnormal()), "{id} made a denormal");
        let last_sound = tail.iter().rposition(|f| f[0] != 0.0 || f[1] != 0.0).map_or(0, |at| at + 1);
        assert!(last_sound < RATE as usize * 39, "{id} still sounds {} s into silence", last_sound as f32 / RATE as f32);
    }
}

#[test]
fn continuous_parameters_glide_without_zipper_noise() {
    let registry = Registry::new();
    for id in ids() {
        let info = registry.info(&id).unwrap().clone();
        for param in info.params.iter().filter(|param| param.scale != ParamScale::Steps) {
            // A rounded bit depth steps by design.
            if param.unit == ParamUnit::Bits {
                continue;
            }
            let index = param.index.get() as usize - 1;
            let mut unit = registry.create(&id, RATE).unwrap();
            unit.set_param(index, 0.0);
            unit.reset();
            let sine = |i: usize| [0.25 * (TAU_F * 220.0 * i as f32 / RATE as f32).sin(); 2];
            // A jump shows as a spike in the second difference, which a 220 Hz sine keeps tiny at any level.
            let bends = |heard: &[[f32; 2]]| heard.windows(3).map(|w| (0..2).map(|side| (w[2][side] - 2.0 * w[1][side] + w[0][side]).abs()).fold(0.0, f32::max)).fold(0.0f32, f32::max);
            // The rest windows span a whole sweep of the slowest beat-synced unit, so they see every phase.
            let before = run(unit.as_mut(), 24_000.0, 0, RATE as usize * 3, sine);
            unit.set_param(index, 1.0);
            let during = run(unit.as_mut(), 24_000.0, RATE as usize * 3, RATE as usize / 5, sine);
            let after = run(unit.as_mut(), 24_000.0, RATE as usize * 16 / 5, RATE as usize * 3, sine);
            let steady = bends(&before[RATE as usize / 2..]).max(bends(&after[RATE as usize / 2..]));
            let moved = bends(&during);
            assert!(moved <= steady * 1.5 + 0.005, "{id} {}: {moved} per frame while gliding, {steady} at rest", param.name.as_str());
        }
    }
}

const TAU_F: f32 = std::f32::consts::TAU;
