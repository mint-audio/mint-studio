import { useEffect, useRef, useState } from "react";
import type { Workspace } from "../bridge/control";
import { ALL_DECKS } from "../bridge/engine";
import type { DeckCount } from "../state/decks";
import { isMac, KEY_BINDINGS, type KeyBinding } from "../commands/keymap";
import { shortcutLabel } from "../commands/registry";
import { Icon } from "../components/Icon";
import { useFrame } from "../components/useFrame";
import { useServices, useStore, useStudio } from "../services";
import { anythingPlaying } from "./audible";
import { barBeatText, liveBarBeat } from "./clockText";
import { SPOKEN_HINT_MS, useShellHints } from "./hints";
import { RestoreDecks } from "./RestoreDecks";
import { BOOTH_WINDOW } from "../workspace/layout";
import { useKeyBindings } from "../workspace/useKeyBindings";
import { useJobs } from "./useJobs";
import { baseName, folderOf } from "../panels/export/labels";

/** How long a notification stays in the centre slot unless another replaces it (DESIGN.md, Hint bar). */
export const NOTICE_MS = 10_000;

const INTERACTIVE = "button, a[href], input, select, textarea, [role=slider], [role=button], [role=option], [role=tab], [role=menuitem], [role=radio], [role=checkbox], [role=switch], [role=gridcell]";

/** What a binding's fixed param must equal on the control; a `{ "$from": … }` param is bound when the key fires, so any control matches it. */
const matchesParam = (fixed: unknown, given: unknown): boolean =>
  (typeof fixed === "object" && fixed !== null && "$from" in fixed) || JSON.stringify(fixed) === JSON.stringify(given);

/** The control's command params from `data-command-params` (JSON), or none. */
function controlParams(control: HTMLElement): Readonly<Record<string, unknown>> {
  const raw = control.dataset.commandParams;
  if (!raw) return {};
  const parsed: unknown = JSON.parse(raw);
  return typeof parsed === "object" && parsed !== null ? parsed as Record<string, unknown> : {};
}

/**
 * What the hint bar says about a control: its `data-hint` (else its tooltip or accessible name), the key in use for its `data-command`
 * with its `data-command-params` (a key whose fixed params, such as deck and index, differ from the control's is another control's key),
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
  const params = command ? controlParams(control) : {};
  const shortcut = command
    ? bindings.find((binding) => binding.spec.id === command && Object.entries(binding.shortcut.params ?? {}).every(([key, fixed]) => matchesParam(fixed, params[key])))?.shortcut
    : undefined;
  if (shortcut) parts.push(shortcutLabel(shortcut, mac));
  const disabled = control.matches(":disabled, [aria-disabled=true]");
  if (disabled && control.dataset.hintDisabled) parts.push(control.dataset.hintDisabled);
  return parts.join(" · ");
}

/** The attributes `describeControl` reads: a change to any of them on the hovered control re-describes it. */
const DESCRIBED = ["data-hint", "title", "aria-label", "data-command", "data-command-params", "disabled", "aria-disabled", "data-hint-disabled"];

/**
 * Follows the pointer and keyboard focus over the whole window and answers the description of the control under either. A control that
 * changes under a still pointer (a pad turned on, the lock unlocked, by a click, a key or the engine) is described again, so the bar
 * never contradicts it. The pointer's hint clears when it leaves the window, when the window loses focus, and when the workspace changes
 * under a still pointer.
 */
function useControlHint(workspace: Workspace): string | null {
  const [hovered, setHovered] = useState<string | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const bindings = useKeyBindings();
  useEffect(() => {
    // The described controls (the closest with a hint, else the closest interactive one): React keeps them while it swaps their insides.
    let hoveredControl: Element | null = null;
    let focusedControl: Element | null = null;
    const controlOf = (element: Element | null) => element?.closest("[data-hint]") ?? element?.closest(INTERACTIVE) ?? null;
    const describe = (control: Element | null) => (control?.isConnected ? describeControl(control, isMac(), bindings) : null);
    const watch = new MutationObserver(() => {
      setHovered(describe(hoveredControl));
      if (focusedControl) setFocused(describe(focusedControl));
    });
    const observe = () => {
      watch.disconnect();
      for (const control of [hoveredControl, focusedControl]) if (control) watch.observe(control, { attributes: true, attributeFilter: DESCRIBED });
    };
    const onOver = (event: PointerEvent) => {
      hoveredControl = controlOf(event.target as Element | null);
      observe();
      setHovered(describe(hoveredControl));
    };
    const onOut = (event: PointerEvent) => {
      if (event.relatedTarget !== null) return;
      hoveredControl = null;
      observe();
      setHovered(null);
    };
    const onLeave = () => {
      hoveredControl = null;
      observe();
      setHovered(null);
    };
    const onFocus = (event: FocusEvent) => {
      const element = event.target as HTMLElement;
      focusedControl = element.matches?.(":focus-visible") ? controlOf(element) : null;
      observe();
      setFocused(describe(focusedControl));
    };
    const onBlur = () => {
      focusedControl = null;
      observe();
      setFocused(null);
    };
    document.addEventListener("pointerover", onOver);
    document.addEventListener("pointerout", onOut);
    document.documentElement.addEventListener("pointerleave", onLeave);
    window.addEventListener("blur", onLeave);
    document.addEventListener("focusin", onFocus);
    document.addEventListener("focusout", onBlur);
    return () => {
      watch.disconnect();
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

/** The time of day as "HH:MM", renewed at each minute by a timer rather than the frame loop, which stops in an idle window. */
function useWallTime(): string {
  const read = () => {
    const now = new Date();
    return `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  };
  const [time, setTime] = useState(read);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    const next = () => {
      setTime(read());
      timer = setTimeout(next, 60_000 - (Date.now() % 60_000));
    };
    timer = setTimeout(next, 60_000 - (Date.now() % 60_000));
    return () => clearTimeout(timer);
  }, []);
  return time;
}

/** Shown when nothing is hovered: the master clock's tempo and bar, and the time of day. */
function IdleClock({ workspace }: { workspace: Workspace }) {
  const { studio } = useServices();
  const bpm = useStudio((state) => state.clock?.bpm ?? null);
  // As the top bar's clock: parked in Studio while it runs free with nothing playing.
  const parked = useStudio((state) => workspace === "studio" && state.clock !== null && state.clock.source !== "internal" && state.clock.masterDeck === null && !anythingPlaying(state));
  const position = useRef<HTMLSpanElement>(null);
  const time = useWallTime();
  useFrame(() => {
    // Written only when it changes.
    const bar = barBeatText(parked ? null : liveBarBeat(studio));
    if (position.current && position.current.textContent !== bar) position.current.textContent = bar;
  });
  return (
    <span className="hint-idle">
      <span className="hint-clock">Clock <strong>{bpm === null ? "–" : bpm.toFixed(2)}</strong> BPM · bar <strong ref={position}>–.–</strong></span>
      <span className="hint-wall" aria-label="Time of day">{time}</span>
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
function Output({ workspace }: { workspace: Workspace }) {
  const { commands, studio } = useServices();
  const output = useStudio((state) => state.output);
  const available = useStudio((state) => state.outputAvailable);
  const connected = useStudio((state) => state.connection === "connected");
  if (!connected) return null;
  if (!available || !output || output.host === null) {
    // Settings open in Studio only (DESIGN.md, What each shows): Booth says where, Studio opens them on Audio.
    if (workspace === "booth") return <span className="hint-item hint-output">No output device · choose one in Studio's Settings</span>;
    return (
      <button
        type="button" className="hint-item hint-output hint-link" data-command="view.settings" data-hint="Open Settings to choose an audio output"
        onClick={() => void commands.run("view.settings", {}).then((response) => { if (!response.ok) studio.fail("Settings", response.error.message); })}
      >No output device · choose one in Settings</button>
    );
  }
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

/** Running jobs: the one that moved last; its name truncates, its percentage and the count of others never do. */
function Jobs() {
  const jobs = useJobs();
  if (jobs.length === 0) return null;
  const [first, ...rest] = jobs;
  const percent = first!.fraction === null || first!.finished ? null : `${Math.round(first!.fraction * 100)}%`;
  const summary = first!.finished ? first!.label : `${jobs.length} job${jobs.length === 1 ? "" : "s"} running: ${first!.label}${percent ? ` ${percent}` : ""}`;
  return (
    <span className="hint-item hint-job" role="status" aria-label={summary}>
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

  // When a recording stops, say where its file went: the folder is the engine's (record.configure), not one the DJ picked.
  const recording = useStudio((state) => state.recording);
  const lastRecording = useRef(recording);
  useEffect(() => {
    const before = lastRecording.current;
    lastRecording.current = recording;
    if (recording?.state !== "stopped" || before?.state !== "recording") return;
    const folder = folderOf(recording.path);
    hints.say(`Recording saved: ${baseName(recording.path)}${folder ? ` in ${folder}` : ""}`);
  }, [hints, recording]);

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
        {left ? <span className="hint-text">{spoken ? <Icon name="help" size={14} /> : null}{left}</span> : <IdleClock workspace={workspace} />}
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
        <Output workspace={workspace} />
      </div>
    </footer>
  );
}
