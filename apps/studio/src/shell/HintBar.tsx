import { useEffect, useRef, useState } from "react";
import type { Workspace } from "../bridge/control";
import { ALL_DECKS } from "../bridge/engine";
import type { DeckCount } from "../state/decks";
import { isMac, KEY_BINDINGS, type KeyBinding } from "../commands/keymap";
import { shortcutLabel } from "../commands/registry";
import { Icon } from "../components/Icon";
import { useFrame } from "../components/useFrame";
import { useServices, useStore, useStudio } from "../services";
import { barBeatText, liveBarBeat } from "./clockText";
import { SPOKEN_HINT_MS, useShellHints } from "./hints";
import { RestoreDecks } from "./RestoreDecks";
import { BOOTH_WINDOW } from "../workspace/layout";
import { useKeyBindings } from "../workspace/useKeyBindings";
import { useJobs } from "./useJobs";

/** How long a notification stays in the centre slot unless another replaces it (DESIGN.md, Hint bar). */
export const NOTICE_MS = 10_000;

const INTERACTIVE = "button, a[href], input, select, textarea, [role=slider], [role=button], [role=option], [role=tab], [role=menuitem], [role=radio], [role=checkbox], [role=switch], [role=gridcell]";

/**
 * What the hint bar says about a control: its `data-hint` (else its tooltip or accessible name), the key in use for its `data-command`,
 * and, when it is disabled, its `data-hint-disabled` reason.
 */
export function describeControl(element: Element | null, mac = isMac(), bindings: readonly KeyBinding[] = KEY_BINDINGS): string | null {
  const hinted = element?.closest<HTMLElement>("[data-hint]");
  const control = hinted ?? element?.closest<HTMLElement>(INTERACTIVE) ?? null;
  if (!control) return null;
  const text = control.dataset.hint ?? control.getAttribute("title") ?? control.getAttribute("aria-label") ?? null;
  if (!text) return null;
  const parts = [text];
  const command = control.dataset.command;
  const shortcut = command ? bindings.find((binding) => binding.spec.id === command)?.shortcut : undefined;
  if (shortcut) parts.push(shortcutLabel(shortcut, mac));
  const disabled = control.matches(":disabled, [aria-disabled=true]");
  if (disabled && control.dataset.hintDisabled) parts.push(control.dataset.hintDisabled);
  return parts.join(" · ");
}

/**
 * Follows the pointer and keyboard focus over the whole window and answers the description of the control under either. The pointer's
 * hint clears when it leaves the window, when the window loses focus, and when the workspace changes under a still pointer.
 */
function useControlHint(workspace: Workspace): string | null {
  const [hovered, setHovered] = useState<string | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const bindings = useKeyBindings();
  useEffect(() => {
    const onOver = (event: PointerEvent) => setHovered(describeControl(event.target as Element | null, isMac(), bindings));
    const onOut = (event: PointerEvent) => { if (event.relatedTarget === null) setHovered(null); };
    const onLeave = () => setHovered(null);
    const onFocus = (event: FocusEvent) => setFocused((event.target as HTMLElement).matches?.(":focus-visible") ? describeControl(event.target as Element, isMac(), bindings) : null);
    const onBlur = () => setFocused(null);
    document.addEventListener("pointerover", onOver);
    document.addEventListener("pointerout", onOut);
    document.documentElement.addEventListener("pointerleave", onLeave);
    window.addEventListener("blur", onLeave);
    document.addEventListener("focusin", onFocus);
    document.addEventListener("focusout", onBlur);
    return () => {
      document.removeEventListener("pointerover", onOver);
      document.removeEventListener("pointerout", onOut);
      document.documentElement.removeEventListener("pointerleave", onLeave);
      window.removeEventListener("blur", onLeave);
      document.removeEventListener("focusin", onFocus);
      document.removeEventListener("focusout", onBlur);
    };
  }, [bindings]);
  useEffect(() => setHovered(null), [workspace]);
  return hovered ?? focused;
}

/** Shown when nothing is hovered: the master clock's tempo and bar, and the time of day. */
function IdleClock() {
  const { studio } = useServices();
  const bpm = useStudio((state) => state.clock?.bpm ?? null);
  const position = useRef<HTMLSpanElement>(null);
  const wall = useRef<HTMLSpanElement>(null);
  useFrame(() => {
    if (position.current) position.current.textContent = barBeatText(liveBarBeat(studio));
    if (wall.current) {
      const now = new Date();
      wall.current.textContent = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
    }
  });
  return (
    <span className="hint-idle">
      <span className="hint-clock">Clock <strong>{bpm === null ? "–" : bpm.toFixed(2)}</strong> BPM · bar <strong ref={position}>–.–</strong></span>
      <span className="hint-wall" aria-label="Time of day" ref={wall} />
    </span>
  );
}

function WindowTooSmall({ workspace, decks }: { workspace: Workspace; decks: DeckCount }) {
  const [size, setSize] = useState(() => ({ width: window.innerWidth, height: window.innerHeight }));
  useEffect(() => {
    const onResize = () => setSize({ width: window.innerWidth, height: window.innerHeight });
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  const need = BOOTH_WINDOW[decks];
  if (workspace !== "booth" || (size.width >= need.width && size.height >= need.height)) return null;
  return <span className="hint-pill hint-pill-danger" role="status"><Icon name="warning" size={12} />Window too small for Booth: {need.width}×{need.height} needed</span>;
}

/** Output device and latency: the device name truncates, the latency never does; rate, buffer and any fallback are in the tooltip. */
function Output() {
  const output = useStudio((state) => state.output);
  const available = useStudio((state) => state.outputAvailable);
  const connected = useStudio((state) => state.connection === "connected");
  if (!connected) return null;
  if (!available || !output || output.host === null) return <span className="hint-item hint-output">No output device · choose one in Setup</span>;
  const latency = output.measuredRoundTripMs ?? output.reportedLatencyMs;
  const device = output.device ?? output.host.toUpperCase();
  const ms = `${latency.toFixed(1)} ms${output.measuredRoundTripMs === null ? "" : " measured"}`;
  const full = `${device} · ${(output.sampleRate / 1000).toFixed(1)} kHz · ${output.bufferFrames} frames · ${ms}${output.fallback ? ` · fell back: ${output.fallback}` : ""}`;
  return (
    <span className="hint-item hint-output" title={full} aria-label={`Output: ${full}`}>
      <span className="hint-output-device" aria-hidden="true">{device}</span>
      <span className="hint-output-ms" aria-hidden="true"> · {ms}</span>
    </span>
  );
}

/** Running jobs: the first job's name truncates, its percentage and the count of others never do. */
function Jobs() {
  const jobs = useJobs();
  if (jobs.length === 0) return null;
  const [first, ...rest] = jobs;
  const percent = first!.fraction === null ? null : `${Math.round(first!.fraction * 100)}%`;
  return (
    <span className="hint-item hint-job" role="status" aria-label={`${jobs.length} job${jobs.length === 1 ? "" : "s"} running: ${first!.label}${percent ? ` ${percent}` : ""}`}>
      <span className="hint-job-bar" aria-hidden="true"><span style={{ width: `${Math.round((first!.fraction ?? 0) * 100)}%` }} data-indeterminate={first!.fraction === null || undefined} /></span>
      <span className="hint-job-label" aria-hidden="true" title={first!.label}>{first!.label}</span>
      {percent ? <span className="hint-job-percent" aria-hidden="true">{percent}</span> : null}
      {rest.length > 0 ? <span className="hint-job-percent" aria-hidden="true">+{rest.length}</span> : null}
    </span>
  );
}

/**
 * The 28 px strip under every workspace (DESIGN.md, Hint bar). Left: what the control under the pointer or focus does, a spoken hint, or
 * the clock when idle. Centre: the latest notification, kept for 10 s or until the next. Right: output, jobs and the Booth size warning.
 */
export function HintBar({ workspace, decks }: { workspace: Workspace; decks: DeckCount }) {
  const { studio } = useServices();
  const hints = useShellHints();
  const spoken = useStore(hints.spoken, (value) => value);
  const control = useControlHint(workspace);
  const notice = useStudio((state) => state.notice);

  useEffect(() => {
    if (!spoken) return;
    const timer = setTimeout(() => hints.clear(spoken.id), SPOKEN_HINT_MS);
    return () => clearTimeout(timer);
  }, [hints, spoken]);

  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => { if (studio.state.get().notice === notice) studio.dismissNotice(); }, NOTICE_MS);
    // A refusal that named a deck shows on that deck's reserved line too; once that line clears (the deck loaded, or a later command on
    // it went through) the refusal is resolved and leaves the centre slot with it.
    const onDeck = (state: ReturnType<typeof studio.state.get>) => ALL_DECKS.some((deck) => state.decks[deck].error?.message === notice.message);
    const named = onDeck(studio.state.get());
    const stop = named ? studio.state.subscribe(() => {
      const state = studio.state.get();
      if (state.notice === notice && !onDeck(state)) studio.dismissNotice();
    }) : () => undefined;
    return () => {
      clearTimeout(timer);
      stop();
    };
  }, [notice, studio]);

  const left = spoken?.text ?? control;
  return (
    <footer className="hintbar" aria-label="Hint bar">
      <div className="hint-left" data-spoken={spoken ? true : undefined}>
        {left ? <span className="hint-text">{spoken ? <Icon name="help" size={14} /> : null}{left}</span> : <IdleClock />}
      </div>
      {/* What the shell says is announced politely; hover and focus hints are not, so moving around stays quiet. A new hint replaces the node, so the same words said twice are heard twice. */}
      <div className="visually-hidden" role="status" aria-live="polite">{spoken ? <span key={spoken.id}>{spoken.text}</span> : null}</div>
      <div className="hint-centre" role="status" aria-live="polite">
        <RestoreDecks />
        {notice ? (
          <span className="hint-notice">
            <Icon name="warning" size={14} />
            <strong>{notice.component}</strong>
            <span className="hint-notice-text" title={notice.message}>{notice.message}</span>
            <button type="button" className="hint-dismiss" aria-label="Dismiss notification" onClick={() => studio.dismissNotice()}><Icon name="x" size={12} /></button>
          </span>
        ) : null}
      </div>
      <div className="hint-right">
        <WindowTooSmall workspace={workspace} decks={decks} />
        <Jobs />
        <Output />
      </div>
    </footer>
  );
}
