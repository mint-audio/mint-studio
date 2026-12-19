import {
  BUILTIN_THEMES, applyCssVars, themeToCssVars,
} from "@mint-studio/theme";
import {
  ColourSwatch, ColourSwatchPicker, ContextMenu, Dialog, EMPTY_SELECTION, Glyph, HoldButton, Kbd, MenuButton, Pad, Popover,
  ProgressBar, ProgressRing, Rating, SegmentedControl, Sheet, StateBlock, Tabs, TagChip, TagInput, ToastQueue, Toasts, Toggle, Tooltip, TreeView, Truncate,
  VirtualTable, type MenuEntry, type PadState, type Selection, type SortKey, type TableColumn, type TagFilterMode, type TagOption, type TrackColour,
  type TreeNode, TRACK_COLOURS,
} from "@mint-studio/ui";
import { useMemo, useRef, useState, type ReactNode } from "react";
import type { ControlResponse } from "../bridge/control";
import { commandItem } from "../components/commandMenu";
import { useFrame } from "../components/useFrame";
import { useServices } from "../services";
import { galleryTracks, sortTracks, type GalleryTrack } from "./galleryData";
import "./gallery.css";

type Size = "studio" | "booth";

const themeId = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-");

function applyTheme(name: string, reduced: boolean): void {
  const theme = BUILTIN_THEMES.find((one) => themeId(one.name) === name) ?? BUILTIN_THEMES[0]!;
  applyCssVars(document.documentElement, themeToCssVars(theme, { reducedMotion: reduced }));
  document.documentElement.dataset.reducedMotion = String(reduced);
}

function Section({ title, note, children, wide }: { readonly title: string; readonly note?: string; readonly children: ReactNode; readonly wide?: boolean }) {
  return (
    <section className="gallery-card" data-wide={wide || undefined} aria-label={title}>
      <header className="gallery-card-head">
        <h2>{title}</h2>
        {note ? <p>{note}</p> : null}
      </header>
      <div className="gallery-card-body">{children}</div>
    </section>
  );
}

function Row({ label, children }: { readonly label: string; readonly children: ReactNode }) {
  return (
    <div className="gallery-row">
      <span className="gallery-row-label">{label}</span>
      <div className="gallery-row-items">{children}</div>
    </div>
  );
}

const PAD_STATES: readonly { readonly state: PadState; readonly label: string }[] = [
  { state: "empty", label: "Empty" }, { state: "loaded", label: "Vocal chop" }, { state: "queued", label: "Kick roll" },
  { state: "playing", label: "Bass stab" }, { state: "stopping", label: "Pad swell" }, { state: "pending", label: "Capture" }, { state: "failed", label: "Riser" },
];
const PAD_TONES: readonly TrackColour[] = ["aqua", "orange", "green", "blue", "purple", "pink", "red"];
const PASS_BEATS = 8;

/** Pads driven by the master clock of the engine: the playing ring is the pass, the queued blink is the beat. */
function PadsDemo({ size }: { readonly size: Size }) {
  const { studio } = useServices();
  const playing = useRef<HTMLDivElement>(null);
  const stopping = useRef<HTMLDivElement>(null);
  const [phase, setPhase] = useState<number | undefined>(undefined);
  useFrame(() => {
    const beat = studio.liveClockBeat();
    const pass = beat === null ? 0.35 : (beat % PASS_BEATS) / PASS_BEATS;
    for (const element of [playing.current, stopping.current]) element?.style.setProperty("--pad-progress", String(pass));
    const next = beat === null ? undefined : beat - Math.floor(beat) < 0.5 ? 0 : 0.5;
    setPhase((now) => (now === next ? now : next));
  });
  return (
    <div className="gallery-pads" role="group" aria-label="Pad states">
      {PAD_STATES.map(({ state, label }, at) => (
        <figure key={state} className="gallery-pad-figure">
          <Pad
            ref={state === "playing" ? playing : state === "stopping" ? stopping : undefined}
            state={state}
            label={state === "empty" ? undefined : label}
            mode={state === "empty" || state === "pending" ? undefined : (["loop", "retrigger", "loop", "oneshot", "gate", "loop", "loop"] as const)[at]}
            tone={`var(--track-${PAD_TONES[at]!})`}
            detail={state === "empty" || state === "pending" ? undefined : `${[4, 2, 8, 8, 16, 4, 2][at]} beats`}
            phase={phase}
            pendingLabel="Capturing"
            size={size}
          />
          <figcaption>{state}</figcaption>
        </figure>
      ))}
      <figure className="gallery-pad-figure">
        <Pad state="empty" target size={size} aria-label="Capture target, empty" />
        <figcaption>capture target</figcaption>
      </figure>
    </div>
  );
}

const TAGS: readonly TagOption[] = [
  { id: "t1", label: "Warm-up", category: "Set" }, { id: "t2", label: "Peak", category: "Set" }, { id: "t3", label: "Closing", category: "Set" },
  { id: "t4", label: "Dark", category: "Mood" }, { id: "t5", label: "Euphoric", category: "Mood" }, { id: "t6", label: "Dreamy", category: "Mood" },
  { id: "t7", label: "Vocal", category: "Element" }, { id: "t8", label: "Acid", category: "Element" }, { id: "t9", label: "Breakbeat", category: "Element" },
];

const TREE: readonly TreeNode[] = [
  { id: "src-local", label: "Local files", icon: "folder", detail: "1,890" },
  { id: "src-mint", label: "Mint", icon: "plug", detail: "Signed out", disabled: true },
  { id: "lib", label: "Library", icon: "folder", children: [
    { id: "f-gigs", label: "Gigs", icon: "folder", children: [
      { id: "c-warm", label: "Warm-up", icon: "crate", detail: "42" },
      { id: "c-peak", label: "Peak time", icon: "crate", detail: "65" },
      { id: "s-new", label: "New this month", icon: "smart", detail: "18" },
    ] },
    { id: "c-ideas", label: "Ideas", icon: "crate", detail: "0" },
    { id: "s-130", label: "128–132 BPM, A minor", icon: "smart", detail: "211" },
  ] },
  { id: "clips", label: "Clips", icon: "clip", detail: "22" },
  { id: "history", label: "History", icon: "history" },
];

const TRACK_DRAG = "application/x-gallery-tracks";

function TableDemo({ size, toasts }: { readonly size: Size; readonly toasts: ToastQueue }) {
  const all = useMemo(() => galleryTracks(20_000), []);
  const [sort, setSort] = useState<readonly SortKey[]>([{ column: "title", direction: "ascending" }]);
  const [selection, setSelection] = useState<Selection>(EMPTY_SELECTION);
  const [ratings, setRatings] = useState<ReadonlyMap<string, number>>(new Map());
  const rows = useMemo(() => sortTracks(all, sort), [all, sort]);
  const columns = useMemo<readonly TableColumn<GalleryTrack>[]>(() => [
    { id: "title", title: "Title", width: 260, sortable: true, cell: (track) => <Truncate text={track.title} className="gallery-strong" /> },
    { id: "artist", title: "Artist", width: 190, sortable: true, cell: (track) => <Truncate text={track.artist} /> },
    { id: "bpm", title: "BPM", width: 72, align: "end", sortable: true, cell: (track) => track.bpm.toFixed(1) },
    { id: "key", title: "Key", width: 76, align: "center", sortable: true, cell: (track) => track.key },
    { id: "time", title: "Time", width: 72, align: "end", sortable: true, cell: (track) => `${Math.floor(track.seconds / 60)}:${String(track.seconds % 60).padStart(2, "0")}` },
    { id: "rating", title: "Rating", width: 116, sortable: true, cell: (track) => (
      <Rating size="compact" label={`Rating of ${track.title}`} value={ratings.get(track.id) ?? track.rating} onChange={(value) => setRatings((now) => new Map(now).set(track.id, value))} />
    ) },
    { id: "colour", title: "Colour", width: 104, sortable: true, cell: (track) => <ColourSwatch colour={track.colour} /> },
    { id: "genre", title: "Genre", width: 140, sortable: true, cell: (track) => <Truncate text={track.genre} /> },
    { id: "label", title: "Label", width: 160, sortable: true, cell: (track) => <Truncate text={track.label} /> },
    { id: "year", title: "Year", width: 64, align: "end", sortable: true, cell: (track) => track.year },
    { id: "energy", title: "Energy", width: 80, align: "end", sortable: true, cell: (track) => track.energy.toFixed(2) },
    { id: "plays", title: "Plays", width: 64, align: "end", sortable: true, cell: (track) => track.plays },
    { id: "added", title: "Added", width: 108, align: "end", sortable: true, cell: (track) => track.added },
  ], [ratings]);
  const selected = selection.keys.size;
  return (
    <div className="gallery-table-wrap">
      <p className="gallery-caption" role="status">
        {rows.length.toLocaleString("en")} tracks · {selected === 0 ? "nothing selected" : `${selected} selected`} · sorted by {sort.map((key) => `${key.column} ${key.direction === "ascending" ? "↑" : "↓"}`).join(", ")}
      </p>
      <div className="gallery-table">
        <VirtualTable
          label="Generated tracks"
          size={size}
          columns={columns}
          rowCount={rows.length}
          rowAt={(index) => rows[index]}
          rowKey={(track) => track.id}
          sort={sort}
          onSortChange={setSort}
          selection={selection}
          onSelectionChange={setSelection}
          onRowActivate={(track) => toasts.push({ tone: "info", title: `Load ${track.title}`, detail: "Enter or double click activates a row." })}
          rowProps={(track) => ({
            draggable: true,
            onDragStart: (event) => {
              const keys = selection.keys.has(track.id) ? [...selection.keys] : [track.id];
              event.dataTransfer.setData(TRACK_DRAG, JSON.stringify(keys));
              event.dataTransfer.effectAllowed = "copy";
            },
          })}
        />
      </div>
    </div>
  );
}

function TreeDemo({ size, toasts }: { readonly size: Size; readonly toasts: ToastQueue }) {
  const [selected, setSelected] = useState<string | null>("c-warm");
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set(["lib", "f-gigs"]));
  const [refusal, setRefusal] = useState("Drag rows from the table onto a crate.");
  return (
    <div className="gallery-tree">
      <TreeView
        label="Library"
        size={size}
        nodes={TREE}
        selected={selected}
        onSelect={(node) => setSelected(node.id)}
        expanded={expanded}
        onExpandedChange={setExpanded}
        onActivate={(node) => toasts.push({ tone: "info", title: `Open ${node.label}` })}
        canDrop={(node, event) => {
          if (!event.dataTransfer.types.includes(TRACK_DRAG)) return { refused: "Only tracks can be dropped here" };
          if (node.icon === "crate") return true;
          if (node.icon === "smart") return { refused: "Smart crates fill themselves from their rules" };
          return { refused: `${node.label} is not a crate` };
        }}
        onDropRefused={setRefusal}
        onDrop={(node, event) => {
          const keys = JSON.parse(event.dataTransfer.getData(TRACK_DRAG)) as string[];
          toasts.push({ tone: "success", title: `Added ${keys.length} track${keys.length === 1 ? "" : "s"} to ${node.label}` });
        }}
      />
      <p className="gallery-caption" aria-live="polite">{refusal}</p>
    </div>
  );
}

function SwatchPopover() {
  const [colour, setColour] = useState<TrackColour | null>("aqua");
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={button} type="button" className="studio-button" aria-haspopup="dialog" aria-expanded={open} onClick={() => setOpen(!open)} data-hint="Choose the track colour">
        <ColourSwatch colour={colour} />
        <Glyph name="chevron-down" size={12} />
      </button>
      <Popover open={open} anchor={button.current} onClose={() => setOpen(false)} label="Track colour">
        <ColourSwatchPicker value={colour} onChange={(next) => { setColour(next); setOpen(false); button.current?.focus(); }} />
      </Popover>
    </>
  );
}

/** Every shared primitive of `@mint-studio/ui` with live state, at `/?gallery` in the browser build (DESIGN.md is the contract). */
export function Gallery() {
  const { commands } = useServices();
  const params = new URLSearchParams(window.location.search);
  const [theme, setTheme] = useState(() => {
    const asked = params.get("theme");
    const name = BUILTIN_THEMES.some((one) => themeId(one.name) === asked) ? asked! : themeId(BUILTIN_THEMES[0]!.name);
    applyTheme(name, params.has("reduced"));
    return name;
  });
  const [reduced, setReduced] = useState(() => params.has("reduced"));
  const [size, setSize] = useState<Size>(params.get("size") === "booth" ? "booth" : "studio");
  const toasts = useMemo(() => new ToastQueue(), []);
  const [quantize, setQuantize] = useState("beat");
  const [jump, setJump] = useState(4);
  const [keylock, setKeylock] = useState(true);
  const [slip, setSlip] = useState(false);
  const [autoGain, setAutoGain] = useState(true);
  const [tab, setTab] = useState<"club" | "rekordbox" | "reports">("club");
  const [rating, setRating] = useState(3);
  const [colour, setColour] = useState<TrackColour | null>("green");
  const [filters, setFilters] = useState<Readonly<Record<string, TagFilterMode>>>({ t4: "any", t7: "all", t8: "none" });
  const [tags, setTags] = useState<readonly TagOption[]>([TAGS[0]!, TAGS[4]!]);
  const [catalog, setCatalog] = useState<readonly TagOption[]>(TAGS);
  const [held, setHeld] = useState("Hold the button for 800 ms.");
  const [dialog, setDialog] = useState<"dialog" | "sheet" | null>(null);
  const [progress, setProgress] = useState(0.42);

  const report = (label: string, response: ControlResponse) => {
    if (response.ok) toasts.push({ tone: "success", title: `${label}: done` });
    else toasts.push({ tone: "failed", title: label, detail: `${response.error.code}: ${response.error.message}` });
  };
  const workspace = size;
  const deckMenu: readonly MenuEntry[] = [
    { kind: "heading", id: "h-deck", label: "Deck A" },
    commandItem(commands, "deck.play_pause", { workspace, audible: false, params: { deck: 1 }, id: "play-a", onResult: report }),
    commandItem(commands, "deck.cue", { workspace, audible: false, params: { deck: 1 }, id: "cue-a", onResult: report }),
    commandItem(commands, "deck.sync.toggle", { workspace, audible: false, params: { deck: 1 }, id: "sync-a", onResult: report }),
    { kind: "separator", id: "s1" },
    { id: "send", label: "Send to", items: [
      commandItem(commands, "deck.play_pause", { workspace, audible: false, params: { deck: 2 }, id: "play-b", label: "Play or pause deck B", onResult: report }),
      { id: "crate", label: "Crate: Warm-up", onSelect: () => toasts.push({ tone: "success", title: "Sent to Warm-up" }) },
      { id: "pad", label: "Pad row 1", disabled: true, disabledReason: "Load it on a deck and capture, or drop a clip" },
    ] },
    commandItem(commands, "view.help", { workspace, audible: false, onResult: report }),
    { kind: "separator", id: "s2" },
    commandItem(commands, "deck.eject", { workspace, audible: false, params: { deck: 1 }, id: "eject-a", hold: true, danger: true, onResult: report }),
  ];
  const rowMenu: readonly MenuEntry[] = [
    { id: "load", label: "Load to deck A", shortcut: "Shift+←", onSelect: () => toasts.push({ tone: "info", title: "Load to deck A" }) },
    { id: "colour", label: "Colour", items: TRACK_COLOURS.map((one) => ({ id: one, label: one[0]!.toUpperCase() + one.slice(1), mark: <span className="studio-swatch-dot" data-colour={one} />, checked: one === colour, onSelect: () => setColour(one) })) },
    { id: "rename", label: "Rename", shortcut: "F2", onSelect: () => toasts.push({ tone: "info", title: "Rename" }) },
    { kind: "separator", id: "s" },
    { id: "delete", label: "Remove from crate", danger: true, hold: true, shortcut: "Delete", onSelect: () => toasts.push({ tone: "success", title: "Removed from crate" }) },
  ];

  return (
    <div className="gallery" data-size={size}>
      <header className="gallery-top">
        <div className="gallery-brand">
          <span className="gallery-logo" aria-hidden="true" />
          <h1>Studio kit</h1>
          <span className="studio-badge">@mint-studio/ui</span>
        </div>
        <div className="gallery-controls">
          <SegmentedControl label="Theme" value={theme} onChange={(name) => { setTheme(name); applyTheme(name, reduced); }}
            options={BUILTIN_THEMES.map((one) => ({ value: themeId(one.name), label: one.name }))} />
          <SegmentedControl label="Target size" value={size} onChange={setSize}
            options={[{ value: "studio", label: "Studio" }, { value: "booth", label: "Booth" }]} />
          <Toggle label="Reduced motion" checked={reduced} onChange={(next) => { setReduced(next); applyTheme(theme, next); }} />
        </div>
      </header>

      <main className="gallery-grid">
        <Section title="Buttons, keys and tooltips" note="Tooltips feed the hint bar through data-hint; truncated text shows its full value.">
          <Row label="Buttons">
            <button type="button" className="studio-button studio-button-primary">Primary</button>
            <button type="button" className="studio-button">Secondary</button>
            <button type="button" className="studio-button studio-button-ghost">Ghost</button>
            <button type="button" className="studio-button" disabled data-hint-disabled="Load a track first">Disabled</button>
          </Row>
          <Row label="Kbd">
            <Kbd keys="Ctrl+K" /><Kbd keys="Shift+F10" /><Kbd keys="Ctrl+Shift+Z" /><Kbd keys="Space" />
          </Row>
          <Row label="Tooltip">
            <Tooltip text="Tap the master tempo">
              <button type="button" className="studio-button" aria-label="Tap tempo"><Glyph name="history" size={16} /></button>
            </Tooltip>
            <Tooltip text="Lock the Booth layout">
              <button type="button" className="studio-button" aria-label="Lock layout"><Glyph name="lock" size={16} /></button>
            </Tooltip>
            <span className="gallery-narrow"><Truncate text="Endless Corridors of Light (Extended Sunrise Mix)" /></span>
          </Row>
        </Section>

        <Section title="Segmented control, toggles, tabs">
          <Row label="Quantize">
            <SegmentedControl label="Quantize" size={size} value={quantize} onChange={setQuantize} command="grid.quantize"
              options={[{ value: "off", label: "Off" }, { value: "beat", label: "Beat" }, { value: "bar", label: "Bar" }, { value: "2bars", label: "2 bars" }, { value: "4bars", label: "4 bars", disabled: true, disabledReason: "Needs engine 1.2" }]} />
          </Row>
          <Row label="Beat jump">
            <SegmentedControl label="Beat jump size" size={size === "booth" ? "booth" : "compact"} value={jump} onChange={setJump}
              options={[0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32].map((beats) => ({ value: beats, label: beats < 1 ? `1/${1 / beats}` : String(beats), ariaLabel: `${beats} beats` }))} />
          </Row>
          <Row label="Toggles">
            <Toggle variant="button" label="Keylock" checked={keylock} onChange={setKeylock} size={size} />
            <Toggle variant="button" label="Slip" checked={slip} onChange={setSlip} size={size} />
            <Toggle label="Auto-gain on load" checked={autoGain} onChange={setAutoGain} size={size} />
            <Toggle label="Disabled" checked={false} onChange={() => undefined} disabled disabledReason="No output device" />
          </Row>
          <Tabs label="Export" size={size} value={tab} onChange={setTab}
            tabs={[{ id: "club", label: "Prepare for rekordbox" }, { id: "rekordbox", label: "rekordbox XML" }, { id: "reports", label: "Reports", badge: "3" }]}>
            {(id) => <p className="gallery-caption">{id === "club" ? "Target folder, scope and profile go here." : id === "rekordbox" ? "Import and export rekordbox XML." : "Three reports from earlier exports."}</p>}
          </Tabs>
        </Section>

        <Section title="Menus and popovers" note="Items come from the control registry: label, key, Booth hold rule and refusals.">
          <Row label="Menu">
            <MenuButton label="Deck A actions" items={deckMenu} large={size === "booth"}>Deck A <Glyph name="chevron-down" size={12} /></MenuButton>
            <SwatchPopover />
          </Row>
          <ContextMenu label="Track actions" items={rowMenu} large={size === "booth"} className="gallery-context">
            <div className="gallery-context-target" tabIndex={0} data-hint="Right-click or Shift+F10 for the track menu">
              <ColourSwatch colour={colour} showName={false} />
              <span><strong>Night Drive</strong> · Vela Marín</span>
              <span className="gallery-muted">Right-click, Shift+F10 or the Menu key</span>
            </div>
          </ContextMenu>
        </Section>

        <Section title="Hold to confirm" note="800 ms; a ring fills, release cancels. Space or Enter held works too.">
          <Row label="Hold">
            <HoldButton required className="studio-button studio-button-danger gallery-hold" onConfirm={() => setHeld("Deck A ejected.")} onCancel={() => setHeld("Hold to eject deck A")}>
              <Glyph name="close" size={14} /> Eject deck A
            </HoldButton>
            <HoldButton required={false} className="studio-button" onConfirm={() => setHeld("Not audible: ejected at once.")}>Eject (silent deck)</HoldButton>
          </Row>
          <p className="gallery-caption" role="status">{held}</p>
        </Section>

        <Section title="Progress">
          <ProgressBar label="Splitting stems" value={progress} showLabel />
          <ProgressBar label="Scanning Music folder" value={null} showLabel valueText="1,204 files" />
          <ProgressBar label="Club export failed at" value={0.68} tone="danger" showLabel />
          <Row label="Rings">
            <ProgressRing label="Analysis" value={progress} size={36} showValue />
            <ProgressRing label="Download" value={0.9} size={24} />
            <ProgressRing label="Waiting" value={null} size={24} />
            <ProgressRing label="Paused" value={0.3} tone="muted" size={24} />
            <button type="button" className="studio-button" onClick={() => setProgress((now) => (now >= 1 ? 0 : Math.min(1, now + 0.17)))}>Advance</button>
          </Row>
        </Section>

        <Section title="Rating, colour, tags">
          <Row label="Rating">
            <Rating value={rating} onChange={setRating} size={size} label="Rating of Night Drive" />
            <Rating value={4} label="Read-only rating" />
          </Row>
          <ColourSwatchPicker value={colour} onChange={setColour} size={size} />
          <Row label="Filters">
            {TAGS.slice(3, 9).map((tag) => (
              <TagChip key={tag.id} label={tag.label} size={size} mode={filters[tag.id] ?? "off"} onModeChange={(mode) => setFilters((now) => ({ ...now, [tag.id]: mode }))} />
            ))}
          </Row>
          <TagInput
            label="Tags of Night Drive"
            value={tags}
            options={catalog}
            onAdd={(tag) => setTags((now) => [...now, tag])}
            onRemove={(tag) => setTags((now) => now.filter((one) => one.id !== tag.id))}
            onCreate={(label) => {
              const tag = { id: `new-${label}`, label, category: "Custom" };
              setCatalog((now) => [...now, tag]);
              setTags((now) => [...now, tag]);
            }}
          />
        </Section>

        <Section title="Pads" note="Playing ring and queued blink follow the engine's master clock." wide>
          <PadsDemo size={size} />
        </Section>

        <Section title="Virtual table" note="20,000 generated rows; rows and columns are windowed. Shift+click a header for a second sort key." wide>
          <TableDemo size={size} toasts={toasts} />
        </Section>

        <Section title="Tree view" note="Crates accept dropped rows; folders and smart crates refuse with a reason.">
          <TreeDemo size={size} toasts={toasts} />
        </Section>

        <Section title="Toasts and dialogs" note="Failures stay until dismissed. Dialogs and sheets are Studio only.">
          <Row label="Toasts">
            <button type="button" className="studio-button" onClick={() => toasts.push({ tone: "info", title: "Analysis queued", detail: "12 tracks, about 2 minutes." })}>Info</button>
            <button type="button" className="studio-button" onClick={() => toasts.push({ tone: "success", title: "Exported 42 tracks", action: { label: "Open folder", run: () => undefined } })}>Success</button>
            <button type="button" className="studio-button studio-button-danger" onClick={() => toasts.push({ tone: "failed", title: "Stems", detail: "cuda_unavailable: CUDA crashed; DirectML is used.", action: { label: "Retry", run: () => undefined } })}>Failure</button>
          </Row>
          <Row label="Dialogs">
            <button type="button" className="studio-button" disabled={size === "booth"} data-hint-disabled="Booth never opens a dialog" onClick={() => setDialog("dialog")}>Open dialog</button>
            <button type="button" className="studio-button" disabled={size === "booth"} data-hint-disabled="Booth never opens a dialog" onClick={() => setDialog("sheet")}>Open sheet</button>
          </Row>
        </Section>

        <Section title="States" note="Pending, empty, unavailable and failed never look alike." wide>
          <div className="gallery-states">
            <StateBlock kind="pending" title="Splitting stems" detail="CUDA · about 12× faster than real time" progress={progress * 100} />
            <StateBlock kind="empty" title="This crate is empty" detail="Drag songs here from the library, or use Send to." />
            <StateBlock kind="unavailable" title="Mint is signed out" detail="Sign in to browse your Mint library."><button type="button" className="studio-button">Sign in</button></StateBlock>
            <StateBlock kind="failed" title="Library failed" detail="io_error: the library file could not be read."><button type="button" className="studio-button">Retry</button></StateBlock>
          </div>
        </Section>
      </main>

      <Dialog open={dialog === "dialog"} onClose={() => setDialog(null)} title="Save edit as version" description="A new version of Night Drive's edit list."
        footer={<><button type="button" className="studio-button" onClick={() => setDialog(null)}>Cancel</button><button type="button" className="studio-button studio-button-primary" onClick={() => setDialog(null)}>Save</button></>}>
        <label className="gallery-field">Name<input className="studio-input" defaultValue="Radio edit" /></label>
      </Dialog>
      <Sheet open={dialog === "sheet"} onClose={() => setDialog(null)} title="Settings" description="Audio, stems, library and controllers." width="regular">
        <div className="gallery-sheet">
          <Toggle label="Auto-gain on load" checked={autoGain} onChange={setAutoGain} />
          <Toggle label="Keylock by default" checked={keylock} onChange={setKeylock} />
          <ProgressBar label="Benchmark" value={0.62} showLabel />
        </div>
      </Sheet>
      <Toasts queue={toasts} />
    </div>
  );
}
