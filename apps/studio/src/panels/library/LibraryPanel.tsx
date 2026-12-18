import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ControlResponse } from "../../bridge/control";
import type { DeckId } from "../../bridge/engine";
import type { PluginInfo } from "../../bridge/host";
import { TRACK_COLOURS, type CrateKind, type CrateNode, type LibraryTrack, type Rating, type SmartRules, type SortField, type SortKey, type TrackColour, type Uid } from "../../bridge/library";
import { allowedIn, commandSpec } from "../../commands/registry";
import { DECK_LETTER, ratioSemitones } from "../../components/format";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { usePlugins } from "../../components/usePlugins";
import { useServices, useStore, useStudio } from "../../services";
import { audibleDecks } from "../../shell/audible";
import { masterDeck } from "../../state/studio";
import { useVisibleDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { COLOUR_NAME, Swatch } from "./cells";
import { ClipList } from "./ClipList";
import { ColumnChooser } from "./ColumnChooser";
import { columnSpec, BOOTH_COLUMNS, type ColumnId } from "./columns";
import { jobTracker } from "./jobs";
import { shifted, keyText } from "./keys";
import { Menu, type MenuItem } from "./Menu";
import { libraryUi, sameNode, type LibraryNode, type LibraryUi, type RailOptions } from "./model";
import { Popover } from "./Popover";
import { buildQuery, filtered, type Reference } from "./query";
import { RuleEditor } from "./RuleEditor";
import { SEARCH_PREFIXES } from "./search";
import { SourceTree, type TreeEdits } from "./SourceTree";
import { SuggestionsRail, type Outgoing } from "./SuggestionsRail";
import { TagBar } from "./TagBar";
import { TagPicker } from "./TagPicker";
import { ROW_HEIGHT, TrackTable, type TableEdits } from "./TrackTable";
import { loadBlocker, useLibraryActions } from "./useLibraryActions";
import { useClips, useCrateTree, useHistorySessions, useSourceAuth, useTagCatalog } from "./useLibraryData";
import { usePagedTracks } from "./usePagedTracks";

const SEARCH_DEBOUNCE_MS = 150;

/** The master deck's facts the library measures against, as one string so the store selector keeps its identity. */
function referenceOf(state: Parameters<typeof masterDeck>[0], deck: DeckId | null): string {
  if (deck === null) return "";
  const slot = state.decks[deck];
  if (slot.stage === "empty" || !slot.trackUid && !slot.track) return "";
  const key = slot.analysis?.key ?? null;
  const semitones = slot.transport.keylock ? slot.transport.pitchSemitones : slot.transport.pitchSemitones + ratioSemitones(slot.transport.tempoRatio);
  return JSON.stringify({
    deck, uid: slot.trackUid, title: slot.track?.title ?? null, playing: slot.transport.playing, pitch: Math.round(semitones * 10) / 10,
    bpm: slot.transport.bpm, beatsPerBar: slot.transport.beatsPerBar, key: key ? shifted({ tonic: key.tonic, mode: key.mode }, semitones) : null,
  });
}

interface ReferenceFacts {
  readonly deck: DeckId;
  readonly uid: Uid | null;
  readonly title: string | null;
  readonly playing: boolean;
  readonly pitch: number;
  readonly bpm: number | null;
  readonly beatsPerBar: number;
  readonly key: { tonic: number; mode: "major" | "minor" } | null;
}

const uniqueName = (taken: readonly string[], base: string) => {
  const lower = new Set(taken.map((name) => name.toLowerCase()));
  if (!lower.has(base.toLowerCase())) return base;
  for (let n = 2; ; n += 1) if (!lower.has(`${base} ${n}`.toLowerCase())) return `${base} ${n}`;
};

const label = (id: string, fallback: string) => commandSpec(id)?.label ?? fallback;

/** The Library panel (DESIGN.md, Library): Studio's full collection manager and Booth's slim browser over the same state. */
export function LibraryPanel() {
  const services = useServices();
  const { library, host, analysis, documents, view, commands, studio } = services;
  const workspace = useWorkspaceMode();
  const variant = workspace === "booth" ? "booth" : "studio";
  const store = libraryUi(documents);
  const ui = useStore(store, (state) => state);
  const update = useCallback((change: Partial<LibraryUi>) => store.update((state) => ({ ...state, ...change })), [store]);
  const plugins = usePlugins();
  const sources = useMemo(() => plugins?.filter((plugin) => plugin.extensionPoints.includes("source")) ?? null, [plugins]);
  const [authAttempt, setAuthAttempt] = useState(0);
  const auth = useSourceAuth(host, sources ?? [], authAttempt);
  const [treeAttempt, setTreeAttempt] = useState(0);
  const tree = useCrateTree(library, treeAttempt);
  const tags = useTagCatalog(library);
  const catalog = tags.kind === "ready" ? tags.value : null;
  const sessions = useHistorySessions(library);
  const [clipsAttempt, setClipsAttempt] = useState(0);
  const clips = useClips(library, clipsAttempt);
  const actions = useLibraryActions();
  const tracker = jobTracker(analysis, host);
  const jobs = useStore(tracker.state, (state) => state);
  const visible = useVisibleDecks();
  const audibleKey = useStudio((state) => audibleDecks(state).join(","));
  const audible = useMemo(() => new Set(audibleKey ? audibleKey.split(",").map(Number) as DeckId[] : []), [audibleKey]);
  const focusDeck = useStore(view, (state) => state.focusDeck);
  const masterText = useStudio((state) => referenceOf(state, masterDeck(state)));
  const focusText = useStudio((state) => referenceOf(state, focusDeck));
  const master = useMemo(() => (masterText ? (JSON.parse(masterText) as ReferenceFacts) : null), [masterText]);
  const focused = useMemo(() => (focusText ? (JSON.parse(focusText) as ReferenceFacts) : null), [focusText]);
  const [search, setSearch] = useState(ui.search);
  const searchInput = useRef<HTMLInputElement>(null);
  const [menu, setMenu] = useState<{ label: string; items: readonly MenuItem[]; at: { x: number; y: number } } | null>(null);
  const [popover, setPopover] = useState<{ kind: "colour" | "tags" | "columns" | "picker"; anchor: HTMLElement; tracks: readonly LibraryTrack[] } | null>(null);
  const [renaming, setRenaming] = useState<Uid | null>(null);
  const [readOnly, setReadOnly] = useState(false);
  const [recovered, setRecovered] = useState<string | null>(null);
  const [reveal, setReveal] = useState<Uid | null>(null);
  const menuReturn = useRef<HTMLElement | null>(null);

  // The search box applies after a short pause; the store keeps the text for the other workspace.
  useEffect(() => {
    if (search === ui.search) return;
    const timer = setTimeout(() => update({ search, active: 0, selected: [], scrollTop: 0 }), SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [search, ui.search, update]);

  useEffect(() => library.subscribe((event) => {
    if (event.type === "library.recovered") setRecovered(event.corrupt_copy);
  }), [library]);

  const reference: Reference & { name: string | null } = {
    key: master?.key ?? null, bpm: master?.bpm ?? null, name: master ? `deck ${DECK_LETTER[master.deck]}` : null,
  };
  const node = ui.node;
  const nodeSource: PluginInfo | null = node.kind === "source" ? sources?.find((plugin) => plugin.id === node.plugin) ?? null : null;
  const crates = tree.kind === "ready" ? tree.value.nodes : [];
  const crateNode = node.kind === "crate" ? crates.find((one) => one.uid === node.uid) ?? null : null;
  const sourceBlocked = node.kind === "source" && (!nodeSource || !["ready", "degraded"].includes(nodeSource.lifecycle) || (auth[nodeSource.id] && auth[nodeSource.id]!.state !== "signed-in"));
  const built = buildQuery(ui, catalog, reference);
  const listing = node.kind !== "clips" && !sourceBlocked && !(node.kind === "source" && !auth[node.plugin]) && !(node.kind === "crate" && tree.kind !== "ready");
  const paged = usePagedTracks(library, listing ? built.query : null);
  const columns = variant === "booth" ? BOOTH_COLUMNS : ui.columns;

  // The selection the registry's keys act on (`selection.tracks`, `selection.crate`), in list order.
  useEffect(() => {
    const order = new Map(paged.rows.map((row, at) => [row.uid, at]));
    const tracks = [...ui.selected].sort((a, b) => (order.get(a) ?? Infinity) - (order.get(b) ?? Infinity));
    const crate = node.kind === "crate" ? node.uid : null;
    view.update((state) => ({ ...state, selection: { tracks, crate, source: null } }));
  }, [node, paged.rows, ui.selected, view]);

  // "Show in library": the whole library without filters, walked until the track's row is loaded.
  useEffect(() => {
    if (!reveal || paged.status.kind !== "ready") return;
    const at = paged.indexOf(reveal);
    if (at >= 0) {
      update({ selected: [reveal], active: at, scrollTop: Math.max(0, at * ROW_HEIGHT[variant] - 120) });
      setReveal(null);
    } else if (paged.rows.length < paged.total) paged.reach(paged.rows.length + 500);
    else setReveal(null);
  }, [paged, reveal, update, variant]);

  const failed = (response: ControlResponse) => {
    if (!response.ok && response.error.domain_code === "read_only") setReadOnly(true);
    return response;
  };
  const run = async (title: string, command: string, params: Readonly<Record<string, unknown>>) => failed(await actions.run(title, command, params));
  const allowed = (id: string) => {
    const spec = commandSpec(id);
    return Boolean(spec && allowedIn(spec, workspace) && commands.available(spec));
  };

  const selectNode = (next: LibraryNode) => {
    if (sameNode(next, node)) return;
    update({ node: next, selected: [], active: 0, scrollTop: 0, editing: ui.editing && next.kind === "crate" && next.uid === ui.editing ? ui.editing : null });
  };

  useEffect(() => {
    const stops = [
      commands.provide("focus_search", () => {
        searchInput.current?.focus();
        searchInput.current?.select();
      }),
      commands.provide("browse", (params) => {
        const rows = paged.rows;
        if (rows.length === 0) return;
        const by = "rows" in params ? params.rows : params.move === "up" ? -1 : params.move === "down" ? 1 : 0;
        if (by !== 0) {
          const at = Math.max(0, Math.min(rows.length - 1, store.get().active + by));
          update({ active: at, selected: [rows[at]!.uid] });
          paged.reach(at + 120);
        } else if ("move" in params && params.move === "back") {
          const parent = node.kind === "crate" ? crates.find((one) => one.uid === node.uid)?.parent ?? null : null;
          update({ node: parent ? { kind: "crate", uid: parent } : { kind: "all" }, active: 0, selected: [], scrollTop: 0 });
        }
      }),
      commands.provide("library_reveal", ({ track }) => {
        setSearch("");
        update({ node: { kind: "all" }, search: "", tags: {}, keyFits: false, bpmNear: false, colours: [], sort: [], active: 0, selected: [], scrollTop: 0 });
        setReveal(track);
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [commands, crates, node, paged, store, update]);

  const tableEdits: TableEdits = {
    rate: (uids, rating: Rating) => void run("Library", "track.rate", { uids, rating }),
    openRating: (uids, anchor) => {
      menuReturn.current = anchor;
      const box = anchor.getBoundingClientRect();
      setMenu({
        label: "Rating",
        at: { x: box.left, y: box.bottom + 4 },
        items: ([5, 4, 3, 2, 1, 0] as const).map((rating) => ({
          id: `r${rating}`, label: rating === 0 ? "No rating" : `${"★".repeat(rating)}`, detail: rating === 0 ? undefined : `${rating} of 5`,
          onSelect: () => void run("Library", "track.rate", { uids, rating }),
        })),
      });
    },
    openColour: (tracks, anchor) => setPopover({ kind: "colour", anchor, tracks }),
    openTags: (tracks, anchor) => setPopover({ kind: "tags", anchor, tracks }),
    comment: (track, comment) => void run("Library", "track.comment", { uid: track.uid, comment }),
  };

  const crateItems = (uids: readonly Uid[]): readonly MenuItem[] => {
    const plain = crates.filter((one) => one.kind === "crate");
    if (plain.length === 0) return [{ id: "none", label: "No crates yet", disabled: true }];
    const path = (crate: CrateNode): string => {
      const parent = crates.find((one) => one.uid === crate.parent);
      return parent ? `${path(parent)} / ${crate.name}` : crate.name;
    };
    return plain.map((crate) => ({ id: crate.uid, label: path(crate), detail: crate.count.toLocaleString(), onSelect: () => void actions.addToCrate(crate.uid, crate.name, uids) }));
  };

  /** Decks, crates and pads: the keyboard's way to do what a drag does (DESIGN.md, Library: Send to…). */
  const sendItems = (tracks: readonly LibraryTrack[]): MenuItem[] => {
    const first = tracks[0]!;
    const blocker = loadBlocker(plugins, first);
    const items: MenuItem[] = visible.map((deck) => ({
      id: `deck-${deck}`,
      label: `${label("deck.load", "Load track")} to deck ${DECK_LETTER[deck]}`,
      mark: <span className="deck-chip" data-deck={deck}>{DECK_LETTER[deck]}</span>,
      detail: blocker ? "Cannot load" : audible.has(deck) ? "Playing: hold" : tracks.length > 1 ? "First selected" : undefined,
      disabled: blocker !== null,
      hold: audible.has(deck),
      onSelect: () => void actions.load(deck, first),
    }));
    if (allowed("crate.add")) items.push({ id: "crates", label: label("crate.add", "Add to crate"), items: crateItems(tracks.map((track) => track.uid)) });
    return items;
  };

  const rowMenu = (tracks: readonly LibraryTrack[]): MenuItem[] => {
    const uids = tracks.map((track) => track.uid);
    const one = tracks.length === 1 ? tracks[0]! : null;
    const items: MenuItem[] = sendItems(tracks);
    if (crateNode?.kind === "crate" && allowed("crate.remove")) {
      items.push({ id: "remove-crate", label: `Remove from ${crateNode.name}`, onSelect: () => void run("Library", "crate.remove", { crate: crateNode.uid, tracks: uids }) });
    }
    if (allowed("track.rate")) {
      items.push({
        id: "rate", label: label("track.rate", "Rate"),
        items: ([0, 1, 2, 3, 4, 5] as const).map((rating) => ({
          id: `r${rating}`, label: rating === 0 ? "No rating" : "★".repeat(rating), detail: `Ctrl+${rating}`, onSelect: () => tableEdits.rate(uids, rating),
        })),
      });
    }
    if (allowed("track.colour")) {
      items.push({
        id: "colour", label: label("track.colour", "Colour"),
        items: [
          { id: "none", label: "No colour", mark: <Swatch colour={null} />, onSelect: () => void run("Library", "track.colour", { uids, colour: null }) },
          ...TRACK_COLOURS.map((colour) => ({ id: colour, label: COLOUR_NAME[colour], mark: <Swatch colour={colour} />, onSelect: () => void run("Library", "track.colour", { uids, colour }) })),
        ],
      });
    }
    if (variant === "studio" && allowed("track.tag")) {
      items.push({ id: "tags", label: `${label("track.tag", "Tag")}…`, onSelect: () => menuReturn.current && setPopover({ kind: "tags", anchor: menuReturn.current, tracks }) });
    }
    if (allowed("analysis.run")) {
      items.push({ id: "analyse", label: label("analysis.run", "Analyse"), detail: tracks.length > 1 ? `${tracks.length} tracks` : undefined, onSelect: () => void actions.analyse(uids) });
      if (tracks.some((track) => track.analysis)) items.push({ id: "reanalyse", label: `${label("analysis.run", "Analyse")} again`, onSelect: () => void actions.analyse(uids, true) });
    }
    if (allowed("stems.split")) {
      const loadable = tracks.filter((track) => !loadBlocker(plugins, track));
      items.push({ id: "split", label: label("stems.split", "Prepare stems"), disabled: loadable.length === 0, detail: loadable.length === 0 ? "Not loadable" : undefined, onSelect: () => void actions.splitStems(loadable) });
    }
    if (one && allowed("view.editor")) items.push({ id: "editor", label: label("view.editor", "Open track editor"), onSelect: () => void run("Editor", "view.editor", { track: one.uid }) });
    if (one && (one.flags.missing) && variant === "studio") items.push({ id: "relocate", label: `${label("track.relocate", "Relocate file")}…`, onSelect: () => void actions.relocate(one) });
    if (variant === "studio" && commandSpec("track.remove") && allowedIn(commandSpec("track.remove")!, workspace)) {
      items.push({ id: "remove", label: label("track.remove", "Remove from library"), hold: true, detail: "Hold", onSelect: () => void run("Library", "track.remove", { uids }) });
    }
    return items;
  };

  const openRowMenu = (tracks: readonly LibraryTrack[], at: { x: number; y: number }, send: boolean) => {
    if (tracks.length === 0) return;
    menuReturn.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    // A track cannot go on a pad: pads take clips (DESIGN.md, Library: Drag), so Send to… says how instead.
    const pad: MenuItem = { id: "pad", label: "Pad grid", detail: "Clips only", onSelect: () => actions.say("Load it on a deck and capture, or drop a clip") };
    setMenu({ label: send ? "Send to" : `${tracks.length === 1 ? tracks[0]!.meta.title : `${tracks.length} tracks`}`, items: send ? [...sendItems(tracks), pad] : rowMenu(tracks), at });
  };

  const createNode = async (kind: CrateKind) => {
    const parent = crateNode?.kind === "folder" ? crateNode.uid : null;
    const name = uniqueName(crates.filter((one) => one.parent === parent).map((one) => one.name), kind === "folder" ? "New folder" : kind === "smart" ? "New smart crate" : "New crate");
    const response = kind === "smart"
      ? await run("Library", "crate.create_smart", { name, parent, smart: { rules: { match: "all", rules: [{ field: "bpm", op: "between", value: [120, 128] }] } } satisfies SmartRules })
      : await run("Library", "crate.create", { name, kind, parent });
    if (!response.ok) return;
    const created = response.result as CrateNode;
    if (parent) update({ expanded: [...new Set([...store.get().expanded, parent])] });
    if (kind === "smart") update({ node: { kind: "crate", uid: created.uid }, editing: created.uid, selected: [], active: 0, scrollTop: 0 });
    else setRenaming(created.uid);
  };

  const treeEdits: TreeEdits | null = variant === "studio" ? {
    rename: (crate, name) => void run("Library", "crate.rename", { uid: crate.uid, name }),
    move: (crate, parent, position) => void run("Library", "crate.move", { uid: crate.uid, parent, position }),
    remove: (crate) => {
      void run("Library", "crate.delete", { uid: crate.uid }).then((response) => {
        if (response.ok && node.kind === "crate" && node.uid === crate.uid) update({ node: { kind: "all" }, editing: null, selected: [], active: 0 });
      });
    },
    addTracks: (crate, uids) => void actions.addToCrate(crate.uid, crate.name, uids),
    refuse: actions.say,
    menu: (crate, at) => {
      menuReturn.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      const items: MenuItem[] = [{ id: "rename", label: label("crate.rename", "Rename"), detail: "F2", onSelect: () => setRenaming(crate.uid) }];
      if (crate.kind === "smart") items.push({ id: "rules", label: label("crate.rules", "Edit rules"), onSelect: () => update({ node: { kind: "crate", uid: crate.uid }, editing: crate.uid }) });
      if (crate.kind === "folder") {
        items.push({ id: "new-crate", label: "New crate inside", onSelect: () => { update({ node: { kind: "crate", uid: crate.uid } }); void createNode("crate"); } });
      }
      items.push({ id: "analyse", label: `${label("analysis.run", "Analyse")} all`, disabled: crate.count === 0, onSelect: () => void run("Analysis", "analysis.run", { crate: crate.uid }) });
      items.push({ id: "delete", label: label("crate.delete", "Delete"), hold: crate.count > 0, detail: crate.count > 0 ? `Hold · ${crate.count} tracks` : "Del", onSelect: () => treeEdits!.remove(crate) });
      setMenu({ label: crate.name, items, at });
    },
  } : null;

  /** A header click cycles ascending, descending, off; Shift adds the column as a further order (at most three). */
  const sortBy = (field: SortField, additive: boolean) => {
    const now = ui.sort;
    const existing = now.find((key) => key.field === field);
    const dir = !existing ? "asc" : existing.dir === "asc" ? "desc" : null;
    let next: readonly SortKey[];
    if (additive) next = existing ? (dir ? now.map((key) => (key.field === field ? { field, dir } : key)) : now.filter((key) => key.field !== field)) : [...now, { field, dir: "asc" }];
    else next = existing && now[0]?.field !== field ? [{ field, dir: "asc" }] : dir ? [{ field, dir }] : [];
    update({ sort: next.slice(0, 3), active: 0, scrollTop: 0 });
  };

  const resize = (id: ColumnId, width: number) => update({ columns: ui.columns.map((column) => (column.id === id ? { ...column, width: Math.max(columnSpec(id).min, width) } : column)) });

  const nodeTitle = (() => {
    switch (node.kind) {
      case "all": return "All tracks";
      case "source": return nodeSource?.name ?? "Source";
      case "crate": return crateNode?.name ?? "Crate";
      case "history": return sessions.kind === "ready" ? sessions.value.find((one) => one.uid === node.session)?.name ?? "History" : "History";
      case "clips": return "Clips";
    }
  })();

  const signIn = async (plugin: PluginInfo) => {
    try {
      await host.signIn(plugin.id);
      setAuthAttempt((now) => now + 1);
    } catch (error) {
      studio.fail(plugin.name, error instanceof Error ? error.message : String(error));
    }
  };

  const content = () => {
    if (node.kind === "clips") return <ClipList clips={clips} onRetry={() => setClipsAttempt((now) => now + 1)} variant={variant} actions={actions} />;
    if (node.kind === "source") {
      if (sources === null) return <Skeleton label="Loading sources" lines={8} />;
      if (!nodeSource) return <StateBlock kind="unavailable" title="This source is not installed" detail="Install or turn on a source plugin in Plugins." />;
      if (nodeSource.lifecycle === "failed") {
        return (
          <StateBlock kind="failed" title={`${nodeSource.name} is not working`} detail={nodeSource.statusMessage}>
            <button type="button" className="studio-button" onClick={() => void host.retryPlugin(nodeSource.id)}>Retry {nodeSource.name}</button>
          </StateBlock>
        );
      }
      if (nodeSource.lifecycle === "installed" || nodeSource.lifecycle === "disabled") {
        return (
          <StateBlock kind="unavailable" title={`${nodeSource.name} is off`} detail="Turn it on to list its songs. It only reads what you allow in Plugins.">
            <button type="button" className="studio-button studio-button-primary" onClick={() => host.setPluginEnabled(nodeSource.id, true).catch((error: unknown) => studio.fail(nodeSource.name, error instanceof Error ? error.message : String(error)))}>
              Turn on {nodeSource.name}
            </button>
          </StateBlock>
        );
      }
      if (nodeSource.lifecycle === "starting" || nodeSource.lifecycle === "enabled" || !auth[nodeSource.id]) return <Skeleton label={`Starting ${nodeSource.name}`} lines={8} />;
      if (auth[nodeSource.id]!.state !== "signed-in") {
        return (
          <StateBlock kind="unavailable" title={`Sign in to ${nodeSource.name}`} detail={auth[nodeSource.id]!.state === "expired" ? "The sign-in expired." : "This source needs an account before it can list songs."}>
            <button type="button" className="studio-button studio-button-primary" onClick={() => void signIn(nodeSource)}>Sign in</button>
          </StateBlock>
        );
      }
    }
    if (node.kind === "crate" && tree.kind === "pending") return <TableSkeleton variant={variant} />;
    if (node.kind === "crate" && tree.kind === "ready" && !crateNode) return <StateBlock kind="empty" title="This crate no longer exists" detail="Choose another crate in the tree." />;
    switch (paged.status.kind) {
      case "pending": return <TableSkeleton variant={variant} />;
      case "failed":
        return (
          <StateBlock kind="failed" title={`The library could not list tracks: ${paged.status.code}`} detail={paged.status.message}>
            <button type="button" className="studio-button" onClick={paged.retry}>Retry</button>
          </StateBlock>
        );
      case "ready":
        break;
    }
    if (paged.total === 0) {
      if (filtered(built)) {
        return (
          <StateBlock kind="empty" title="No results" detail={built.search.problems.length > 0 ? built.search.problems.join(" · ") : "Nothing in this view matches the search and filters."}>
            <button type="button" className="studio-button" onClick={() => { setSearch(""); update({ search: "", tags: {}, keyFits: false, bpmNear: false, colours: [] }); }}>Clear search and filters</button>
          </StateBlock>
        );
      }
      switch (node.kind) {
        case "crate":
          if (crateNode?.kind === "smart") {
            return (
              <StateBlock kind="empty" title="No tracks match these rules" detail="Loosen the rules to let tracks in.">
                {variant === "studio" ? <button type="button" className="studio-button" onClick={() => update({ editing: crateNode.uid })}>Edit rules</button> : null}
              </StateBlock>
            );
          }
          return crateNode?.kind === "folder"
            ? <StateBlock kind="empty" title="This folder is empty" detail="Make a crate inside it, or drag crates onto it." />
            : <StateBlock kind="empty" title="This crate is empty" detail="Drag songs onto the crate in the tree, or use Send to… (Ctrl+Enter)." />;
        case "source":
          return (
            <StateBlock kind="empty" title="This source has no songs" detail="Scan it to add its songs to the library.">
              {allowed("library.scan") ? <button type="button" className="studio-button studio-button-primary" onClick={() => void run("Library", "library.scan", { plugin_id: node.plugin })}>Scan {nodeSource?.name}</button> : null}
            </StateBlock>
          );
        case "history": return <StateBlock kind="empty" title="No plays yet" detail="Songs played for 30 seconds or more are listed here." />;
        default: return <StateBlock kind="empty" title="The library is empty" detail="Choose a music folder in Setup, or scan a source from its entry in the tree." />;
      }
    }
    return (
      <TrackTable
        variant={variant}
        label={`Tracks in ${nodeTitle}`}
        paged={paged}
        columns={columns}
        {...(variant === "studio" ? { onResize: resize } : {})}
        sort={ui.sort}
        onSort={sortBy}
        selected={ui.selected}
        active={Math.min(ui.active, Math.max(0, paged.rows.length - 1))}
        onSelect={(selected, active) => update({ selected, active })}
        scrollTop={ui.scrollTop}
        onScrollTop={(scrollTop) => store.update((state) => ({ ...state, scrollTop }))}
        notation={ui.keyNotation}
        reference={reference}
        catalog={catalog}
        plugins={plugins}
        jobs={jobs}
        decks={visible.length === 4 ? [3, 1, 2, 4] : [1, 2]}
        audible={audible}
        actions={actions}
        edits={tableEdits}
        onMenu={openRowMenu}
      />
    );
  };

  const selectedTracks = paged.rows.filter((row) => ui.selected.includes(row.uid));
  const runningAnalysis = Object.values(jobs.analysis).filter((job) => job.state !== "failed").length;
  const runningStems = Object.values(jobs.stems).filter((job) => job.state !== "failed").length;
  const outgoing: Outgoing | null = (() => {
    const source = variant === "studio" && focused?.uid ? focused : master;
    if (!source) return null;
    return { deck: source.deck, track: source.uid, title: source.title, playing: source.playing, pitch: source.pitch, bpm: source.bpm, beatsPerBar: source.beatsPerBar };
  })();

  const tree$ = (
    <SourceTree
      sources={sources}
      auth={auth}
      tree={tree}
      sessions={sessions}
      clips={clips.kind === "ready" ? clips.value.length : null}
      node={node}
      onSelect={(next) => { selectNode(next); if (popover?.kind === "picker") setPopover(null); }}
      expanded={ui.expanded}
      onExpanded={(expanded) => update({ expanded })}
      edits={treeEdits}
      renaming={renaming}
      onRenaming={setRenaming}
      onRetry={() => setTreeAttempt((now) => now + 1)}
      label="Sources and crates"
    />
  );

  const masterLine = master ? `${DECK_LETTER[master.deck]} · ${master.key ? keyText(master.key, ui.keyNotation) : "key ?"} · ${master.bpm ? master.bpm.toFixed(1) : "—"} BPM` : null;

  return (
    <PanelBody label="Library" className="library">
      <div className="lib-root" data-variant={variant} data-rail={ui.rail.open || variant === "booth" ? "open" : "closed"}>
        {recovered ? (
          <div className="lib-banner" role="alert" data-kind="failed">
            <Icon name="warning" size={16} />
            <span>The library was damaged and has been recovered. The damaged copy is kept at <code>{recovered}</code>.</span>
            <button type="button" className="studio-button" onClick={() => setRecovered(null)}>Dismiss</button>
          </div>
        ) : null}
        {readOnly ? (
          <div className="lib-banner" role="status" data-kind="unavailable">
            <Icon name="lock" size={16} />
            <span>The library is read-only: another Mint Studio has it open. Ratings, tags and crates cannot change here until that one closes.</span>
            <button type="button" className="studio-button" onClick={() => setReadOnly(false)}>Try again</button>
          </div>
        ) : null}
        {variant === "studio" ? (
          <nav className="lib-side" aria-label="Library tree">
            <div className="lib-side-tools" role="toolbar" aria-label="New">
              <button type="button" className="studio-button studio-button-ghost" disabled={!allowed("crate.create") || readOnly} onClick={() => void createNode("crate")} title="New crate"><Icon name="plus" size={14} /> Crate</button>
              <button type="button" className="studio-button studio-button-ghost" disabled={!allowed("crate.create") || readOnly} onClick={() => void createNode("folder")} title="New folder"><Icon name="plus" size={14} /> Folder</button>
              <button type="button" className="studio-button studio-button-ghost" disabled={!allowed("crate.create_smart") || readOnly} onClick={() => void createNode("smart")} title="New smart crate"><Icon name="plus" size={14} /> Smart</button>
            </div>
            {tree$}
          </nav>
        ) : null}
        <div className="lib-main">
          <div className="lib-toolbar">
            {variant === "booth" ? (
              <button type="button" className="studio-button lib-picker" aria-haspopup="true" aria-expanded={popover?.kind === "picker"} onClick={(event) => setPopover({ kind: "picker", anchor: event.currentTarget, tracks: [] })}>
                <Icon name="folder" size={18} />
                <span className="lib-picker-name">{nodeTitle}</span>
                <span aria-hidden="true">▾</span>
              </button>
            ) : <h2 className="lib-heading" title={nodeTitle}>{nodeTitle}</h2>}
            <label className="lib-search">
              <Icon name="search" size={16} />
              <span className="visually-hidden">Search the library</span>
              <input
                ref={searchInput}
                className="search-input"
                type="search"
                value={search}
                placeholder="Search, or artist: bpm:120-126 key:8A~ tag:"
                aria-describedby="lib-search-help"
                onChange={(event) => setSearch(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Escape" && search) {
                    event.preventDefault();
                    setSearch("");
                  } else if (event.key === "ArrowDown") {
                    event.preventDefault();
                    event.currentTarget.closest(".lib-main")?.querySelector<HTMLElement>(".lib-table")?.focus();
                  }
                }}
              />
              <kbd aria-hidden="true">Ctrl F</kbd>
            </label>
            <span id="lib-search-help" className="visually-hidden">Field prefixes: {SEARCH_PREFIXES.join(", ")}</span>
            <span className="lib-count" role="status" aria-live="polite">
              {paged.status.kind === "ready" && node.kind !== "clips" && listing ? `${paged.total.toLocaleString()} ${paged.total === 1 ? "track" : "tracks"}` : ""}
            </span>
            {variant === "studio" ? (
              <>
                <button type="button" className="studio-button studio-button-ghost" aria-label="Columns" title="Columns and key notation" aria-haspopup="true" aria-expanded={popover?.kind === "columns"} onClick={(event) => setPopover({ kind: "columns", anchor: event.currentTarget, tracks: [] })}>
                  <Icon name="layout" size={16} />
                </button>
                {!ui.rail.open ? (
                  <button type="button" className="studio-button studio-button-ghost" aria-label="Show suggestions" title="Show suggestions" onClick={() => update({ rail: { ...ui.rail, open: true } })}>
                    <Icon name="automix" size={16} />
                  </button>
                ) : null}
              </>
            ) : null}
          </div>
          <p className="lib-problems" role="status">{built.search.problems.length > 0 ? built.search.problems.join(" · ") : ""}</p>
          <div className="lib-filterline">
            {node.kind !== "clips" ? (
              <TagBar
                catalog={catalog}
                tags={ui.tags}
                onTags={(next) => update({ tags: next, active: 0, scrollTop: 0 })}
                against={master ? `deck ${DECK_LETTER[master.deck]}` : null}
                keyFits={ui.keyFits}
                bpmNear={ui.bpmNear}
                onKeyFits={(keyFits) => update({ keyFits, active: 0, scrollTop: 0 })}
                onBpmNear={(bpmNear) => update({ bpmNear, active: 0, scrollTop: 0 })}
                colourFacets={paged.facets.colour}
                colours={ui.colours}
                onColours={(colours) => update({ colours: colours as TrackColour[], active: 0, scrollTop: 0 })}
              />
            ) : <span className="lib-grow" />}
            {variant === "studio" ? (
              <div className="lib-batch" role="group" aria-label="Selected tracks">
                <button type="button" className="studio-button" disabled={selectedTracks.length === 0 || !allowed("analysis.run")} onClick={() => void actions.analyse(selectedTracks.map((track) => track.uid))}>
                  <Icon name="wave" size={14} /> {label("analysis.run", "Analyse")}{selectedTracks.length > 1 ? ` ${selectedTracks.length}` : ""}
                </button>
                <button type="button" className="studio-button" disabled={selectedTracks.length === 0 || !allowed("stems.split")} onClick={() => void actions.splitStems(selectedTracks.filter((track) => !loadBlocker(plugins, track)))}>
                  <Icon name="stems" size={14} /> Split stems{selectedTracks.length > 1 ? ` ${selectedTracks.length}` : ""}
                </button>
              </div>
            ) : null}
          </div>
          {variant === "studio" && ui.editing && crateNode?.uid === ui.editing && crateNode.kind === "smart" ? (
            <RuleEditor
              key={crateNode.uid}
              crate={crateNode}
              library={library}
              tags={catalog}
              sources={sources ?? []}
              crates={crates}
              onClose={() => update({ editing: null })}
              onSave={(smart) => void run("Library", "crate.rules", { uid: crateNode.uid, smart }).then((response) => { if (response.ok) update({ editing: null }); })}
            />
          ) : null}
          <div className="lib-content">{content()}</div>
          <div className="lib-foot" aria-hidden={variant === "booth" || undefined}>
            {variant === "studio" ? (
              <>
                <span>{ui.selected.length > 0 ? `${ui.selected.length} selected` : ""}</span>
                {runningAnalysis > 0 ? <span>Analysing {runningAnalysis}</span> : null}
                {runningStems > 0 ? <span>Splitting {runningStems}</span> : null}
                {masterLine ? <span className="lib-foot-master">Against {masterLine}</span> : null}
                <span className="lib-grow" />
                <span className="lib-keys"><kbd>Enter</kbd> free deck · <kbd>Shift ←/→</kbd> {DECK_LETTER[actions.pair()[0]]}/{DECK_LETTER[actions.pair()[1]]} · <kbd>Ctrl Enter</kbd> send to · <kbd>Ctrl 0–5</kbd> rate</span>
              </>
            ) : null}
          </div>
        </div>
        {variant === "booth" || ui.rail.open ? (
          <SuggestionsRail
            variant={variant}
            outgoing={outgoing}
            crate={node.kind === "crate" ? node.uid : null}
            options={ui.rail}
            onOptions={(rail: RailOptions) => update({ rail })}
            actions={actions}
            audible={audible}
            loadable={(track) => loadBlocker(plugins, track)}
          />
        ) : null}
      </div>
      {menu ? <Menu label={menu.label} items={menu.items} at={menu.at} onClose={() => setMenu(null)} returnFocus={menuReturn.current} large={variant === "booth"} /> : null}
      {popover?.kind === "colour" ? (
        <Popover anchor={popover.anchor} label="Track colour" onClose={() => setPopover(null)}>
          <div className="lib-colour-grid" role="group" aria-label="Colours">
            {[null, ...TRACK_COLOURS].map((colour) => (
              <button key={colour ?? "none"} type="button" className="lib-chip" aria-pressed={popover.tracks.every((track) => track.user.colour === colour)}
                onClick={() => { void run("Library", "track.colour", { uids: popover.tracks.map((track) => track.uid), colour }); setPopover(null); }}>
                <Swatch colour={colour} /> {colour ? COLOUR_NAME[colour] : "None"}
              </button>
            ))}
          </div>
        </Popover>
      ) : null}
      {popover?.kind === "tags" && catalog ? (
        <Popover anchor={popover.anchor} label="Tags" onClose={() => setPopover(null)}>
          <TagPicker
            tracks={paged.rows.filter((row) => popover.tracks.some((track) => track.uid === row.uid))}
            catalog={catalog}
            onChange={(tag, on) => void run("Library", "track.tag", { uids: popover.tracks.map((track) => track.uid), ...(on ? { add: [tag] } : { remove: [tag] }) })}
            onCreate={(category, name) => void run("Library", "library.tag.create", { category, name }).then((response) => {
              if (response.ok) void run("Library", "track.tag", { uids: popover.tracks.map((track) => track.uid), add: [(response.result as { uid: Uid }).uid] });
            })}
          />
        </Popover>
      ) : null}
      {popover?.kind === "columns" ? (
        <Popover anchor={popover.anchor} label="Columns" onClose={() => setPopover(null)} className="lib-columns-popover">
          <ColumnChooser columns={ui.columns} notation={ui.keyNotation} onColumns={(next) => update({ columns: next })} onNotation={(keyNotation) => update({ keyNotation })} />
        </Popover>
      ) : null}
      {popover?.kind === "picker" ? (
        <Popover anchor={popover.anchor} label="Choose a source or crate" onClose={() => setPopover(null)} className="lib-picker-popover">
          {tree$}
        </Popover>
      ) : null}
    </PanelBody>
  );
}

function TableSkeleton({ variant }: { variant: "studio" | "booth" }) {
  return (
    <div className="lib-skeleton" data-variant={variant} role="status" aria-label="Loading tracks">
      {Array.from({ length: 12 }, (_, at) => (
        <div key={at} className="lib-skeleton-row" aria-hidden="true">
          <span className="studio-skeleton lib-skeleton-art" />
          <span className="studio-skeleton studio-skeleton-line" />
          <span className="studio-skeleton studio-skeleton-line" />
          <span className="studio-skeleton studio-skeleton-line" />
        </div>
      ))}
    </div>
  );
}
