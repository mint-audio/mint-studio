import { applyCssVars, themeToCssVars, type Theme } from "@mint-studio/theme";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { STEM_NAMES } from "../../bridge/engine";
import { STEM_LABEL } from "../../components/format";

/** An element whose `--studio-*` properties are `theme`'s, so everything inside draws in that theme while the app keeps its own. */
export function ThemeScope({ theme, reducedMotion, className, children, label }: { theme: Theme; reducedMotion: boolean; className: string; children: ReactNode; label?: string }) {
  const root = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (root.current) applyCssVars(root.current, themeToCssVars(theme, { reducedMotion }));
  }, [theme, reducedMotion]);
  return (
    <div ref={root} className={className} {...(label ? { role: "img", "aria-label": label } : { "aria-hidden": true })}>
      {children}
    </div>
  );
}

/** A fixed, made-up song shape for the waveform sample: low, mid and high peaks per bin, 0–1. */
const BINS = 96;
const SHAPE = Array.from({ length: BINS }, (_, at) => {
  const phrase = Math.floor(at / 24);
  const lift = [0.45, 0.8, 0.55, 1][phrase]!;
  const beat = at % 4 === 0 ? 1 : at % 2 === 0 ? 0.7 : 0.5;
  const wobble = 0.85 + 0.15 * Math.sin(at * 1.7);
  return { low: lift * beat * wobble, mid: lift * 0.7 * (0.6 + 0.4 * Math.cos(at * 0.9)), high: lift * 0.45 * (0.5 + 0.5 * Math.sin(at * 2.3)) };
});
const PLAYHEAD = 0.42;

function WaveSample() {
  const width = BINS * 4;
  const mid = 28;
  return (
    <svg className="tp-wave" viewBox={`0 0 ${width} 56`} preserveAspectRatio="none">
      {(["low", "mid", "high"] as const).map((band) => (
        <g key={band} className={`tp-wave-${band}`}>
          {SHAPE.map((bin, at) => {
            const height = Math.max(1, bin[band] * 26);
            return <rect key={at} x={at * 4} y={mid - height} width={3} height={height * 2} rx={1} />;
          })}
        </g>
      ))}
      <rect className="tp-wave-played" x={0} y={0} width={width * PLAYHEAD} height={56} />
      <rect className="tp-wave-head" x={width * PLAYHEAD - 1} y={0} width={2} height={56} />
    </svg>
  );
}

const PADS = [
  { look: "empty", text: "+", label: "Empty pad" },
  { look: "loaded", text: "Vox chop", label: "Loaded pad" },
  { look: "queued", text: "Drum loop", label: "Queued pad" },
  { look: "playing", text: "Bassline", label: "Playing pad" },
  { look: "failed", text: "⚠ Missing", label: "Failed pad" },
] as const;

/** Deck, waveform, pads and stems as they draw in the previewed theme. Decorative: the theme's name and checks carry the meaning. */
export function ThemePreview({ theme, reducedMotion }: { theme: Theme; reducedMotion: boolean }) {
  return (
    <ThemeScope theme={theme} reducedMotion={reducedMotion} className="tp" label={`Preview of ${theme.name}: a deck, its waveform, pads and stems`}>
      <div className="tp-deck">
        <span className="tp-chip">A</span>
        <span className="tp-title">
          <span className="tp-song">Night Drive</span>
          <span className="tp-artist">Example Artist</span>
        </span>
        <span className="tp-readout"><span className="tp-readout-label">Remain</span><span className="tp-readout-value">−3:42.1</span></span>
        <span className="tp-readout"><span className="tp-readout-label">BPM</span><span className="tp-readout-value">124.00</span></span>
        <span className="tp-readout tp-readout-key"><span className="tp-readout-label">Key</span><span className="tp-readout-value">8A</span></span>
      </div>
      <div className="tp-wave-box"><WaveSample /></div>
      <div className="tp-row">
        <span className="tp-transport">
          <span className="tp-cue">CUE</span>
          <span className="tp-play">▶</span>
        </span>
        <span className="tp-pads">
          {PADS.map((pad) => <span key={pad.look} className="tp-pad" data-look={pad.look} title={pad.label}>{pad.text}</span>)}
        </span>
      </div>
      <div className="tp-row">
        <span className="tp-stems">
          {STEM_NAMES.map((stem) => <span key={stem} className="tp-stem" data-stem={stem}>{STEM_LABEL[stem]}</span>)}
        </span>
        <span className="tp-text">
          <span className="tp-text-main">Text</span>
          <span className="tp-text-muted">Muted</span>
          <span className="tp-text-danger">⚠ Clip</span>
        </span>
      </div>
    </ThemeScope>
  );
}
