import { Menu, Popover, Skeleton, StateBlock, type Anchor, type MenuAction, type MenuEntry } from "@mint-studio/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ControlResponse } from "../../bridge/control";
import { ALL_DECKS, type DeckId } from "../../bridge/engine";
import type { PluginInfo } from "../../bridge/host";
import { primaryLocation, TRACK_COLOURS, type CrateKind, type CrateNode, type LibraryTrack, type Rating, type SmartRules, type SortField, type SortKey, type Uid } from "../../bridge/library";
import { allowedIn, commandSpec } from "../../commands/registry";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { usePlugins } from "../../components/usePlugins";
import { useServices, useStore, useStudio } from "../../services";
import { audibleDecks } from "../../shell/audible";
import { useVisibleDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { COLOUR_NAME, Swatch } from "./cells";
import { ClipList } from "./ClipList";
import { ColumnChooser } from "./ColumnChooser";
import { columnSpec, BOOTH_COLUMNS, type ColumnId } from "./columns";
import { jobTracker } from "./jobs";
import { keyText } from "./keys";
import { libraryUi, NO_FILTERS, sameNode, type LibraryNode, type LibraryUi, type RailOptions } from "./model";
import { buildQuery, filtered } from "./query";
import { heardKey, referenceDeck, useDeckFacts, useLibraryTrack } from "./reference";
import { RuleEditor, RuleSummary } from "./RuleEditor";
import { SEARCH_PREFIXES } from "./search";
import { SourceTree, type TreeEdits } from "./SourceTree";
import { SuggestionsRail, type Outgoing } from "./SuggestionsRail";
import { facetFilterCount, FitChips, TagBar } from "./TagBar";
import { TagPicker } from "./TagPicker";
import { ROW_HEIGHT, TrackTable, type TableEdits, type TableReference } from "./TrackTable";
import { fileMissing, loadBlocker, useLibraryActions } from "./useLibraryActions";
import { hasAccount, useClips, useCrateTree, useHistorySessions, useSessionPlayed, useSourceAuth, useTagCatalog } from "./useLibraryData";
import { usePagedTracks } from "./usePagedTracks";

const SEARCH_DEBOUNCE_MS = 150;

const uniqueName = (taken: readonly string[], base: string) => {
  const lower = new Set(taken.map((name) => name.toLowerCase()));
  if (!lower.has(base.toLowerCase())) return base;
  for (let n = 2; ; n += 1) if (!lower.has(`${base} ${n}`.toLowerCase())) return `${base} ${n}`;
};

const label = (id: string, fallback: string) => commandSpec(id)?.label ?? fallback;

/** A rating as words: the menu row's name is read aloud, and five star glyphs are not. */
const ratingLabel = (rating: Rating) => (rating === 0 ? "No rating" : `${rating} ${rating === 1 ? "star" : "stars"}`);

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
  const played = useSessionPlayed(library);
  const loadedKey = useStudio((state) => ALL_DECKS.map((deck) => state.decks[deck].trackUid).filter((uid) => uid !== null).join(","));
  const leaveOut = useMemo(() => new Set([...played, ...(loadedKey ? loadedKey.split(",") : [])]), [loadedKey, played]);
  const [clipsAttempt, setClipsAttempt] = useState(0);
  const clips = useClips(library, clipsAttempt);
  const actions = useLibraryActions();
  const tracker = jobTracker(analysis, host);
  const jobs = useStore(tracker.state, (state) => state);
  const visible = useVisibleDecks();
  const audibleKey = useStudio((state) => audibleDecks(state).join(","));
  const audible = useMemo(() => new Set(audibleKey ? audibleKey.split(",").map(Number) as DeckId[] : []), [audibleKey]);
  const focusDeck = useStore(view, (state) => state.focusDeck);
  const master = useDeckFacts(useStudio(referenceDeck));
  const focused = useDeckFacts(focusDeck);
  const masterTrack = useLibraryTrack(master?.uid ?? null);
  const masterKey = master ? heardKey(master, masterTrack) : null;
  const outgoingFacts = variant === "studio" && focused?.uid ? focused : master;
  const outgoingTrack = useLibraryTrack(outgoingFacts?.uid ?? null);
  const [search, setSearch] = useState(ui.search);
  const searchInput = useRef<HTMLInputElement>(null);
  const main = useRef<HTMLDivElement>(null);
  /**
   * Enter in the search box: the rows on screen then. The grid takes focus once other rows (the results it applied) are listed, since
   * the grid is redrawn while they load.
   */
  const focusResults = useRef<readonly LibraryTrack[] | null>(null);
  const [menu, setMenu] = useState<{ label: string; items: readonly MenuEntry[]; anchor: Anchor; placement?: "bottom-start" | "top-start" } | null>(null);
  const [popover, setPopover] = useState<{ kind: "colour" | "tags" | "columns" | "picker" | "filters"; anchor: HTMLElement; tracks: readonly LibraryTrack[] } | null>(null);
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

  const tableDecks = useMemo((): readonly DeckId[] => (visible.length === 4 ? [3, 1, 2, 4] : [1, 2]), [visible.length]);
  const reference = useMemo((): TableReference => ({
    key: masterKey?.key ?? null, bpm: master?.bpm ?? null, name: master ? `deck ${DECK_LETTER[master.deck]}` : null, uid: master?.uid ?? null,
  }), [master, masterKey?.key]);
  const node = ui.node;
  const nodeSource: PluginInfo | null = node.kind === "source" ? sources?.find((plugin) => plugin.id === node.plugin) ?? null : null;
  const crates = tree.kind === "ready" ? tree.value.nodes : [];
  const crateNode = node.kind === "crate" ? crates.find((one) => one.uid === node.uid) ?? null : null;
  const sourceBlocked = node.kind === "source" && (!nodeSource || !["ready", "degraded"].includes(nodeSource.lifecycle) || (hasAccount(nodeSource) && auth[nodeSource.id] && auth[nodeSource.id]!.state !== "signed-in"));
  const built = buildQuery(ui, catalog, reference);
  // A fit filter that is on while the deck has no key or tempo yet filters nothing: say so rather than show everything silently.
  const deckName = master ? `Deck ${DECK_LETTER[master.deck]}` : null;
  const unmet = [
    ...(ui.keyFits && deckName && !reference.key ? [`Key fits is waiting: ${deckName} has no key yet`] : []),
    ...(ui.bpmNear && deckName && !reference.bpm ? [`BPM near is waiting: ${deckName} has no tempo yet`] : []),
  ];
  const listing = node.kind !== "clips" && !sourceBlocked && !(node.kind === "source" && nodeSource && hasAccount(nodeSource) && !auth[node.plugin]) && !(node.kind === "crate" && tree.kind !== "ready");
  const paged = usePagedTracks(library, listing ? built.query : null);
  const columns = variant === "booth" ? BOOTH_COLUMNS : ui.columns;
  const resultsListed = paged.status.kind === "ready" && ui.search === search;
  useEffect(() => {
    if (focusResults.current === null || !resultsListed || paged.rows === focusResults.current) return;
    focusResults.current = null;
    main.current?.querySelector<HTMLElement>(".lib-table")?.focus();
  }, [resultsListed, paged.rows]);

  // The selection the registry's keys act on (`selection.tracks`, `selection.crate`), in list order. With nothing selected, the cursor
  // row is the selection, so the palette's track commands (Rate…) act on the row the DJ is on.
  const cursor = paged.rows[Math.min(ui.active, paged.rows.length - 1)]?.uid ?? null;
  useEffect(() => {
    const order = new Map(paged.rows.map((row, at) => [row.uid, at]));
    const tracks = ui.selected.length > 0 ? [...ui.selected].sort((a, b) => (order.get(a) ?? Infinity) - (order.get(b) ?? Infinity)) : cursor ? [cursor] : [];
    const crate = node.kind === "crate" ? node.uid : null;
    view.update((state) => ({ ...state, selection: { tracks, crate, source: null } }));
  }, [cursor, node, paged.rows, ui.selected, view]);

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
        update({ ...NO_FILTERS, node: { kind: "all" }, sort: [], active: 0, selected: [], scrollTop: 0 });
        setReveal(track);
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [commands, crates, node, paged, store, update]);

  const tableEdits: TableEdits = {
    rate: (uids, rating: Rating) => void run("Library", "track.rate", { uids, rating }),
    openRating: (uids, anchor) => {
      menuReturn.current = anchor;
      setMenu({
        label: "Rating",
        anchor,
        items: ([5, 4, 3, 2, 1, 0] as const).map((rating) => ({ id: `r${rating}`, label: ratingLabel(rating), onSelect: () => void run("Library", "track.rate", { uids, rating }) })),
      });
    },
    openColour: (tracks, anchor) => setPopover({ kind: "colour", anchor, tracks }),
    openTags: (tracks, anchor) => setPopover({ kind: "tags", anchor, tracks }),
    comment: (track, comment) => void run("Library", "track.comment", { uid: track.uid, comment }),
  };

  const crateItems = (uids: readonly Uid[]): readonly MenuAction[] => {
    const plain = crates.filter((one) => one.kind === "crate");
    if (plain.length === 0) return [{ id: "none", label: "No crates yet", disabled: true, disabledReason: "Make a crate in the tree first" }];
    const path = (crate: CrateNode): string => {
      const parent = crates.find((one) => one.uid === crate.parent);
      return parent ? `${path(parent)} / ${crate.name}` : crate.name;
    };
    return plain.map((crate) => ({ id: crate.uid, label: `${path(crate)} (${crate.count.toLocaleString()})`, onSelect: () => void actions.addToCrate(crate.uid, crate.name, uids) }));
  };

  /** Decks, crates and pads: the keyboard's way to do what a drag does (DESIGN.md, Library: Send to…). */
  const sendItems = (tracks: readonly LibraryTrack[]): MenuAction[] => {
    const first = tracks[0]!;
    const blocker = loadBlocker(plugins, first);
    const items: MenuAction[] = visible.map((deck) => ({
      id: `deck-${deck}`,
      label: `${label("deck.load", "Load track")} to deck ${DECK_LETTER[deck]}${tracks.length > 1 ? " (first selected)" : ""}`,
      mark: <span className="deck-chip lib-menu-deck" data-deck={deck}>{DECK_LETTER[deck]}</span>,
      disabled: blocker !== null,
      disabledReason: blocker ?? undefined,
      hold: audible.has(deck),
      onSelect: () => void actions.load(deck, first),
    }));
    if (allowed("crate.add")) items.push({ id: "crates", label: label("crate.add", "Add to crate"), items: crateItems(tracks.map((track) => track.uid)) });
    // The set timeline is Studio's: its controller takes queued songs into the lineup, so the selection need not be dragged across tabs.
    if (variant === "studio") {
      items.push({
        id: "set", label: tracks.length > 1 ? `Add ${tracks.length} songs to the set` : "Add to the set",
        onSelect: () => {
          for (const track of tracks) {
            const location = primaryLocation(track);
            studio.enqueue(location.plugin_id, { id: location.track_id, title: track.meta.title, artist: track.meta.artist, ...(track.meta.duration_ms ? { durationSec: track.meta.duration_ms / 1000 } : {}) });
          }
          actions.say(tracks.length > 1 ? `${tracks.length} songs added to the set` : `${first.meta.title} added to the set`);
        },
      });
    }
    return items;
  };

  const rowMenu = (tracks: readonly LibraryTrack[]): MenuAction[] => {
    const uids = tracks.map((track) => track.uid);
    const one = tracks.length === 1 ? tracks[0]! : null;
    const items: MenuAction[] = sendItems(tracks);
    if (crateNode?.kind === "crate" && allowed("crate.remove")) {
      items.push({ id: "remove-crate", label: `Remove from ${crateNode.name}`, onSelect: () => void run("Library", "crate.remove", { crate: crateNode.uid, tracks: uids }) });
    }
    if (allowed("track.rate")) {
      items.push({
        id: "rate", label: label("track.rate", "Rate"),
        items: ([0, 1, 2, 3, 4, 5] as const).map((rating) => ({
          id: `r${rating}`, label: ratingLabel(rating), shortcut: `Ctrl+${rating}`, onSelect: () => tableEdits.rate(uids, rating),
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
      // Analysis reads the file: a missing one cannot be analysed until it is relocated.
      const present = tracks.filter((track) => !fileMissing(track)).map((track) => track.uid);
      const none = present.length === 0;
      const count = present.length > 1 || present.length < tracks.length ? ` (${present.length} ${present.length === 1 ? "track" : "tracks"})` : "";
      const missing = none ? "File missing: relocate it first" : undefined;
      items.push({ id: "analyse", label: `${label("analysis.run", "Analyse")}${count}`, disabled: none, disabledReason: missing, onSelect: () => void actions.analyse(present) });
      if (tracks.some((track) => track.analysis)) {
        items.push({ id: "reanalyse", label: `${label("analysis.run", "Analyse")} again${count}`, disabled: none, disabledReason: missing, onSelect: () => void actions.analyse(present, true) });
      }
    }
    if (allowed("stems.split")) {
      const loadable = tracks.filter((track) => !loadBlocker(plugins, track));
      items.push({ id: "split", label: label("stems.split", "Prepare stems"), disabled: loadable.length === 0, disabledReason: loadable.length === 0 ? "Not loadable" : undefined, onSelect: () => void actions.splitStems(loadable) });
    }
    if (one && allowed("view.editor")) items.push({ id: "editor", label: label("view.editor", "Open track editor"), onSelect: () => void run("Editor", "view.editor", { track: one.uid }) });
    if (one && fileMissing(one) && variant === "studio") items.push({ id: "relocate", label: `${label("track.relocate", "Relocate file")}…`, onSelect: () => void actions.relocate(one) });
    if (variant === "studio" && commandSpec("track.remove") && allowedIn(commandSpec("track.remove")!, workspace)) {
      items.push({ id: "remove", label: label("track.remove", "Remove from library"), hold: true, danger: true, onSelect: () => void run("Library", "track.remove", { uids }) });
    }
    return items;
  };

  const openRowMenu = (tracks: readonly LibraryTrack[], at: { x: number; y: number }, send: boolean) => {
    if (tracks.length === 0) return;
    menuReturn.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    // A track cannot go on a pad: pads take clips (DESIGN.md, Library: Drag), so Send to… says how instead.
    const pad: MenuAction = { id: "pad", label: "Pad grid (clips only)", onSelect: () => actions.say("Load it on a deck and capture, or drop a clip") };
    setMenu({ label: send ? "Send to" : `${tracks.length === 1 ? tracks[0]!.meta.title : `${tracks.length} tracks`}`, items: send ? [...sendItems(tracks), pad] : rowMenu(tracks), anchor: at });
  };

  // One creation at a time: a second press (or Enter landing on the button) waits for the first, so default names never collide.
  const [creating, setCreating] = useState(false);
  // Names just created, until the tree lists them, so a quick second press cannot pick the same default.
  const createdNames = useRef(new Set<string>());
  const createNode = async (kind: CrateKind) => {
    if (creating) return;
    const parent = crateNode?.kind === "folder" ? crateNode.uid : null;
    for (const listed of crates) createdNames.current.delete(listed.name);
    const name = uniqueName([...crates.filter((one) => one.parent === parent).map((one) => one.name), ...createdNames.current], kind === "folder" ? "New folder" : kind === "smart" ? "New smart crate" : "New crate");
    setCreating(true);
    const response = await (kind === "smart"
      ? run("Library", "crate.create_smart", { name, parent, smart: { rules: { match: "all", rules: [{ field: "bpm", op: "between", value: [120, 128] }] } } satisfies SmartRules })
      : run("Library", "crate.create", { name, kind, parent })).finally(() => setCreating(false));
    if (!response.ok) return;
    const created = response.result as CrateNode;
    createdNames.current.add(created.name);
    if (parent) update({ expanded: [...new Set([...store.get().expanded, parent])] });
    // Every new node is named in place first (its default name selected); a smart crate also opens its rules beside the list.
    if (kind === "smart") update({ node: { kind: "crate", uid: created.uid }, editing: created.uid, selected: [], active: 0, scrollTop: 0 });
    setRenaming(created.uid);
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
      const items: MenuAction[] = [{ id: "rename", label: label("crate.rename", "Rename"), shortcut: "F2", onSelect: () => setRenaming(crate.uid) }];
      if (crate.kind === "smart") items.push({ id: "rules", label: label("crate.rules", "Edit rules"), onSelect: () => update({ node: { kind: "crate", uid: crate.uid }, editing: crate.uid }) });
      if (crate.kind === "folder") {
        items.push({ id: "new-crate", label: "New crate inside", onSelect: () => { update({ node: { kind: "crate", uid: crate.uid } }); void createNode("crate"); } });
      }
      items.push({ id: "analyse", label: `${label("analysis.run", "Analyse")} all`, disabled: crate.count === 0, disabledReason: crate.count === 0 ? "The crate is empty" : undefined, onSelect: () => void run("Analysis", "analysis.run", { crate: crate.uid }) });
      items.push({
        id: "delete", label: `${label("crate.delete", "Delete")}${crate.count > 0 ? ` (${crate.count.toLocaleString()} ${crate.count === 1 ? "track" : "tracks"})` : ""}`, danger: true,
        hold: crate.count > 0, shortcut: crate.count > 0 ? undefined : "Del", onSelect: () => treeEdits!.remove(crate),
      });
      setMenu({ label: crate.name, items, anchor: at });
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
      const state = await host.signIn(plugin.id);
      setAuthAttempt((now) => now + 1);
      if (state.state === "signed-in") actions.say(`Signed in to ${plugin.name} as ${state.account.name}`);
      else studio.fail(plugin.name, state.state === "expired" ? "The sign-in expired before it finished. Sign in again." : "The sign-in did not finish.");
    } catch (error) {
      studio.fail(plugin.name, error instanceof Error ? error.message : String(error));
    }
  };

  const content = () => {
    if (node.kind === "clips") return <ClipList clips={clips} search={ui.search} onRetry={() => setClipsAttempt((now) => now + 1)} variant={variant} actions={actions} />;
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
      if (nodeSource.lifecycle === "starting" || nodeSource.lifecycle === "enabled" || (hasAccount(nodeSource) && !auth[nodeSource.id])) return <Skeleton label={`Starting ${nodeSource.name}`} lines={8} />;
      if (hasAccount(nodeSource) && auth[nodeSource.id]!.state !== "signed-in") {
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
            <button type="button" className="studio-button" onClick={() => { setSearch(""); update({ ...NO_FILTERS, active: 0, scrollTop: 0 }); }}>Clear search and filters</button>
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
            nodeSource && !nodeSource.capabilities?.includes("index") ? (
              <StateBlock kind="empty" title={`No songs from ${nodeSource.name} yet`} detail={`${nodeSource.name} is not scanned: its songs join the library as decks load them.`} />
            ) : <StateBlock kind="empty" title="This source has no songs" detail="Scan it to add its songs to the library.">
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
        decks={tableDecks}
        audible={audible}
        actions={actions}
        edits={tableEdits}
        onMenu={openRowMenu}
      />
    );
  };

  const selectedSet = new Set(ui.selected);
  const selectedTracks = ui.selected.length === 0 ? [] : paged.rows.filter((row) => selectedSet.has(row.uid));
  const runningAnalysis = Object.values(jobs.analysis).filter((job) => job.state !== "failed").length;
  const runningStems = Object.values(jobs.stems).filter((job) => job.state !== "failed").length;
  const outgoing: Outgoing | null = outgoingFacts ? {
    deck: outgoingFacts.deck, track: outgoingFacts.uid, title: outgoingFacts.title, playing: outgoingFacts.playing, pitch: outgoingFacts.semitones,
    bpm: outgoingFacts.bpm, beatsPerBar: outgoingFacts.beatsPerBar,
    analysedAt: outgoingTrack && outgoingTrack.uid === outgoingFacts.uid ? outgoingTrack.analysis?.analyzed_at ?? null : null,
  } : null;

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

  const fitProps = {
    against: master ? `deck ${DECK_LETTER[master.deck]}` : null,
    keyKnown: reference.key !== null,
    bpmKnown: reference.bpm !== null,
    keyFits: ui.keyFits,
    bpmNear: ui.bpmNear,
    onKeyFits: (keyFits: boolean) => update({ keyFits, active: 0, scrollTop: 0 }),
    onBpmNear: (bpmNear: boolean) => update({ bpmNear, active: 0, scrollTop: 0 }),
  };
  const chosen = { bpms: ui.bpms, keys: ui.keys, colours: ui.colours };
  const filterProps = {
    catalog,
    tags: ui.tags,
    onTags: (next: LibraryUi["tags"]) => update({ tags: next, active: 0, scrollTop: 0 }),
    facets: paged.facets,
    chosen,
    onChosen: (next: typeof chosen) => update({ ...next, active: 0, scrollTop: 0 }),
    notation: ui.keyNotation,
    large: variant === "booth",
  };
  const facetFilters = facetFilterCount(ui.tags, chosen);

  const masterLine = master ? `${DECK_LETTER[master.deck]} · ${masterKey ? `${keyText(masterKey.key, ui.keyNotation)}${masterKey.source === "tags" ? " (tag)" : ""}` : "no key yet"} · ${master.bpm ? master.bpm.toFixed(1) : "—"} BPM` : null;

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
              <button type="button" className="studio-button studio-button-ghost" disabled={!allowed("crate.create") || readOnly || creating} onClick={() => void createNode("crate")} title="New crate"><Icon name="plus" size={14} /> Crate</button>
              <button type="button" className="studio-button studio-button-ghost" disabled={!allowed("crate.create") || readOnly || creating} onClick={() => void createNode("folder")} title="New folder"><Icon name="plus" size={14} /> Folder</button>
              <button type="button" className="studio-button studio-button-ghost" disabled={!allowed("crate.create_smart") || readOnly || creating} onClick={() => void createNode("smart")} title="New smart crate"><Icon name="plus" size={14} /> Smart</button>
            </div>
            {tree$}
          </nav>
        ) : null}
        <div className="lib-main" ref={main}>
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
                placeholder={node.kind === "clips" ? "Search clips" : variant === "booth" ? "Search" : "Search · bpm:124 key:8A~ tag:"}
                aria-describedby="lib-search-help"
                onChange={(event) => setSearch(event.target.value)}
                onKeyDown={(event) => {
                  // The grid takes the keys back: Esc on an empty search, ArrowDown, or Enter (which applies the search at once and
                  // lands on the first result; a second Enter loads it, as in the grid). The deck keys work again from there.
                  const table = () => main.current?.querySelector<HTMLElement>(".lib-table");
                  if (event.key === "Escape") {
                    event.preventDefault();
                    if (search) setSearch("");
                    else table()?.focus();
                  } else if (event.key === "ArrowDown") {
                    event.preventDefault();
                    table()?.focus();
                  } else if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                    event.preventDefault();
                    if (search !== ui.search) {
                      focusResults.current = paged.rows;
                      update({ search, active: 0, selected: [], scrollTop: 0 });
                    } else {
                      update({ active: 0, scrollTop: 0 });
                      table()?.focus();
                    }
                  }
                }}
              />
              {variant === "studio" ? <kbd aria-hidden="true">Ctrl F</kbd> : null}
            </label>
            <span id="lib-search-help" className="visually-hidden">Field prefixes: {SEARCH_PREFIXES.join(", ")}</span>
            <span className="lib-count" role="status" aria-live="polite">
              {node.kind === "clips"
                ? clips.kind === "ready" ? `${clips.value.length.toLocaleString()} ${clips.value.length === 1 ? "clip" : "clips"}` : ""
                : paged.status.kind === "ready" && listing ? `${paged.total.toLocaleString()} ${paged.total === 1 ? "track" : "tracks"}` : ""}
            </span>
            {variant === "booth" && node.kind !== "clips" ? (
              // Booth folds the filter line into its toolbar: the fit toggles stay one press away, the rest wait behind Filters.
              <>
                <FitChips {...fitProps} short />
                <button type="button" className="studio-button lib-filters-button" aria-haspopup="true" aria-expanded={popover?.kind === "filters"} data-chosen={facetFilters > 0 || undefined}
                  aria-label={facetFilters > 0 ? `Filters, ${facetFilters} on` : "Filters"} onClick={(event) => setPopover(popover?.kind === "filters" ? null : { kind: "filters", anchor: event.currentTarget, tracks: [] })}>
                  Filters{facetFilters > 0 ? <span className="lib-filters-count" aria-hidden="true">{facetFilters}</span> : null}
                  <span className="lib-chip-caret" aria-hidden="true">▾</span>
                </button>
              </>
            ) : null}
            {variant === "studio" ? (
              <>
                <button type="button" className="studio-button studio-button-ghost" aria-label="Columns" title="Columns and key notation" aria-haspopup="true" aria-expanded={popover?.kind === "columns"} onClick={(event) => setPopover({ kind: "columns", anchor: event.currentTarget, tracks: [] })}>
                  <Icon name="layout" size={16} />
                </button>
                {!ui.rail.open ? (
                  <button type="button" className="studio-button studio-button-ghost" aria-label="Show suggestions" title="Show suggestions" onClick={() => update({ rail: { ...ui.rail, open: true } })}>
                    <Icon name="left" size={16} />
                  </button>
                ) : null}
              </>
            ) : null}
          </div>
          <p className="lib-problems" role="status">{[...built.search.problems, ...unmet].join(" · ")}</p>
          {node.kind !== "clips" && variant === "studio" ? <div className="lib-filterline"><TagBar {...fitProps} {...filterProps} /></div> : null}
          {crateNode?.kind === "smart" && !(variant === "studio" && ui.editing === crateNode.uid) ? (
            <RuleSummary crate={crateNode} total={paged.status.kind === "ready" && listing ? paged.total : null} context={{ tags: catalog, sources: sources ?? [], crates }}
              onEdit={variant === "studio" ? () => update({ editing: crateNode.uid }) : null} />
          ) : null}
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
          {variant === "studio" ? (
            <div className="lib-foot">
              {selectedTracks.length > 0 ? (
                <div className="lib-selection" role="group" aria-label={`${selectedTracks.length} selected`}>
                  <span className="lib-selection-count">{selectedTracks.length.toLocaleString()} selected</span>
                  <button type="button" className="lib-foot-button" disabled={!allowed("analysis.run") || selectedTracks.every(fileMissing)} title={selectedTracks.every(fileMissing) ? "File missing: relocate it first" : undefined}
                    onClick={() => void actions.analyse(selectedTracks.filter((track) => !fileMissing(track)).map((track) => track.uid))}>
                    <Icon name="wave" size={13} /> {label("analysis.run", "Analyse")}
                  </button>
                  <button type="button" className="lib-foot-button" disabled={!allowed("stems.split")} onClick={() => void actions.splitStems(selectedTracks.filter((track) => !loadBlocker(plugins, track)))}>
                    <Icon name="stems" size={13} /> Split stems
                  </button>
                  <button type="button" className="lib-foot-button" aria-haspopup="menu" onClick={(event) => {
                    menuReturn.current = event.currentTarget;
                    setMenu({ label: "Send to", items: sendItems(selectedTracks), anchor: event.currentTarget, placement: "top-start" });
                  }}>
                    Send to…
                  </button>
                  <button type="button" className="lib-foot-button" aria-label="Clear the selection" title="Clear the selection (Esc)" onClick={() => update({ selected: [] })}>
                    <Icon name="x" size={12} />
                  </button>
                </div>
              ) : <span className="lib-selection-count">No selection</span>}
              {runningAnalysis > 0 ? <span className="lib-foot-job"><span className="lib-foot-dot" aria-hidden="true" />Analysing {runningAnalysis}</span> : null}
              {runningStems > 0 ? <span className="lib-foot-job"><span className="lib-foot-dot" aria-hidden="true" />Splitting {runningStems}</span> : null}
              <span className="lib-grow" />
              {masterLine ? <span className="lib-foot-master">Against {masterLine}</span> : null}
              <span className="lib-keys"><kbd>Enter</kbd> load · <kbd>Shift ←/→</kbd> {DECK_LETTER[actions.pair()[0]]}/{DECK_LETTER[actions.pair()[1]]} · <kbd>Ctrl Enter</kbd> send to</span>
            </div>
          ) : null}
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
            job={outgoing?.track ? jobs.analysis[outgoing.track] : undefined}
            deckAnalysing={jobs.deckJobs > 0}
            leaveOut={leaveOut}
          />
        ) : null}
      </div>
      {menu ? (
        <Menu
          open
          anchor={menu.anchor}
          placement={menu.placement ?? "bottom-start"}
          label={menu.label}
          items={menu.items}
          large={variant === "booth"}
          onClose={(reason) => {
            setMenu(null);
            // The kit gives focus back to an element anchor on Escape and Tab; a choice, or a menu opened at a point, returns it here.
            if (reason === "select" || (reason !== "outside" && !(menu.anchor instanceof HTMLElement))) menuReturn.current?.focus();
          }}
        />
      ) : null}
      {popover?.kind === "colour" ? (
        <Popover open anchor={popover.anchor} role="group" label="Track colour" onClose={() => setPopover(null)} className="lib-popover lib-layer">
          {/* One choice of several, as the cue colour on the deck: radios, with "No colour" for none. */}
          <div className="lib-colour-grid" role="radiogroup" aria-label="Colours">
            {[null, ...TRACK_COLOURS].map((colour) => (
              <button key={colour ?? "none"} type="button" role="radio" className="lib-chip" aria-checked={popover.tracks.every((track) => track.user.colour === colour)}
                onClick={() => { void run("Library", "track.colour", { uids: popover.tracks.map((track) => track.uid), colour }); setPopover(null); }}>
                <Swatch colour={colour} /> {colour ? COLOUR_NAME[colour] : "No colour"}
              </button>
            ))}
          </div>
        </Popover>
      ) : null}
      {popover?.kind === "tags" && catalog ? (
        <Popover open anchor={popover.anchor} role="group" label="Tags" onClose={() => setPopover(null)} className="lib-popover lib-layer">
          <TagPicker
            tracks={popover.tracks.map((track) => paged.rows[paged.indexOf(track.uid)] ?? track)}
            catalog={catalog}
            onChange={(tag, on) => void run("Library", "track.tag", { uids: popover.tracks.map((track) => track.uid), ...(on ? { add: [tag] } : { remove: [tag] }) })}
            onCreate={(category, name) => void run("Library", "library.tag.create", { category, name }).then((response) => {
              if (response.ok) void run("Library", "track.tag", { uids: popover.tracks.map((track) => track.uid), add: [(response.result as { uid: Uid }).uid] });
            })}
          />
        </Popover>
      ) : null}
      {popover?.kind === "columns" ? (
        <Popover open anchor={popover.anchor} role="group" label="Columns" onClose={() => setPopover(null)} className="lib-popover lib-layer lib-columns-popover">
          <ColumnChooser columns={ui.columns} notation={ui.keyNotation} onColumns={(next) => update({ columns: next })} onNotation={(keyNotation) => update({ keyNotation })} />
        </Popover>
      ) : null}
      {popover?.kind === "filters" ? (
        <Popover open anchor={popover.anchor} role="group" label="Filters" onClose={() => setPopover(null)} className="lib-popover lib-layer lib-filters-popover">
          <TagBar {...fitProps} {...filterProps} fits={false} wrap />
        </Popover>
      ) : null}
      {popover?.kind === "picker" ? (
        <Popover open anchor={popover.anchor} role="group" label="Choose a source or crate" onClose={() => setPopover(null)} className="lib-popover lib-layer lib-picker-popover" large>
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
