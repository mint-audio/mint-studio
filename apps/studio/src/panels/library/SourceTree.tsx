import { useEffect, useMemo, useRef, useState, type DragEvent, type KeyboardEvent, type ReactNode } from "react";
import { HOLD_MS, HoldRing } from "@mint-studio/ui";
import type { AuthState, PluginInfo } from "../../bridge/host";
import type { CrateNode, CrateTree, HistorySessionSummary, Uid } from "../../bridge/library";
import { Icon } from "../../components/Icon";
import { CRATE_NODE_MIME, LIBRARY_TRACKS_MIME, readDrag, type DraggedLibraryTracks } from "../../components/libraryDrag";
import { ClockIcon, CrateIcon } from "./icons";
import { sameNode, type LibraryNode } from "./model";
import { hasAccount, type Loaded } from "./useLibraryData";

export type TreeItem =
  | { readonly type: "heading"; readonly id: string; readonly label: string }
  | { readonly type: "source"; readonly id: string; readonly plugin: PluginInfo; readonly auth: AuthState | undefined }
  | { readonly type: "all"; readonly id: string }
  /** `crates`: for a folder, how many crates and smart crates it holds at any depth (its track count adds overlapping crates up). */
  | { readonly type: "crate"; readonly id: string; readonly node: CrateNode; readonly depth: number; readonly hasChildren: boolean; readonly crates: number }
  | { readonly type: "clips"; readonly id: string; readonly count: number | null }
  | { readonly type: "history"; readonly id: string }
  | { readonly type: "session"; readonly id: string; readonly session: HistorySessionSummary };

export interface TreeEdits {
  rename(node: CrateNode, name: string): void;
  /** Moves a node: into a folder (`parent`) at `position`. */
  move(node: CrateNode, parent: Uid | null, position: number): void;
  remove(node: CrateNode): void;
  addTracks(node: CrateNode, tracks: readonly Uid[]): void;
  /** Opens the node's menu (rename, rules, analyse, delete) at a point. */
  menu(node: CrateNode, at: { readonly x: number; readonly y: number }): void;
  refuse(text: string): void;
}

export interface SourceTreeProps {
  readonly sources: readonly PluginInfo[] | null;
  readonly auth: Readonly<Record<string, AuthState>>;
  readonly tree: Loaded<CrateTree>;
  readonly sessions: Loaded<readonly HistorySessionSummary[]>;
  readonly clips: number | null;
  readonly node: LibraryNode;
  readonly onSelect: (node: LibraryNode) => void;
  readonly expanded: readonly Uid[];
  readonly onExpanded: (expanded: readonly Uid[]) => void;
  /** Studio edits the tree in place; Booth and the picker only browse it. */
  readonly edits: TreeEdits | null;
  readonly renaming: Uid | null;
  readonly onRenaming: (uid: Uid | null) => void;
  readonly onRetry: () => void;
  readonly label: string;
}

const HISTORY_ROOT = "history";

export const lifecycleWords = (plugin: PluginInfo, auth: AuthState | undefined): string => {
  if (plugin.lifecycle === "ready" || plugin.lifecycle === "degraded") {
    if (hasAccount(plugin) && auth && auth.state !== "signed-in") return auth.state === "expired" ? "sign-in expired" : "signed out";
    return plugin.lifecycle === "degraded" ? "degraded" : "ready";
  }
  return plugin.lifecycle;
};

export const nodeOf = (item: TreeItem): LibraryNode | null => {
  switch (item.type) {
    case "source": return { kind: "source", plugin: item.plugin.id };
    case "all": return { kind: "all" };
    case "crate": return { kind: "crate", uid: item.node.uid };
    case "clips": return { kind: "clips" };
    case "session": return { kind: "history", session: item.session.uid };
    default: return null;
  }
};

/** The flat list of rows the tree shows, in order (folders expanded as asked). */
export function treeItems(props: Pick<SourceTreeProps, "sources" | "auth" | "tree" | "sessions" | "clips" | "expanded">, historyOpen: boolean): readonly TreeItem[] {
  const items: TreeItem[] = [{ type: "heading", id: "h-sources", label: "Sources" }];
  for (const plugin of props.sources ?? []) items.push({ type: "source", id: `source-${plugin.id}`, plugin, auth: props.auth[plugin.id] });
  items.push({ type: "heading", id: "h-library", label: "Library" }, { type: "all", id: "all" });
  if (props.tree.kind === "ready") {
    const children = new Map<Uid | null, CrateNode[]>();
    for (const node of props.tree.value.nodes) children.set(node.parent, [...(children.get(node.parent) ?? []), node]);
    for (const list of children.values()) list.sort((a, b) => a.position - b.position);
    const inside = (uid: Uid): number => (children.get(uid) ?? []).reduce((sum, child) => sum + (child.kind === "folder" ? inside(child.uid) : 1), 0);
    const walk = (parent: Uid | null, depth: number) => {
      for (const node of children.get(parent) ?? []) {
        const hasChildren = (children.get(node.uid)?.length ?? 0) > 0;
        items.push({ type: "crate", id: `crate-${node.uid}`, node, depth, hasChildren, crates: node.kind === "folder" ? inside(node.uid) : 0 });
        if (node.kind === "folder" && props.expanded.includes(node.uid)) walk(node.uid, depth + 1);
      }
    };
    walk(null, 0);
  }
  items.push({ type: "clips", id: "clips", count: props.clips }, { type: "history", id: HISTORY_ROOT });
  if (historyOpen && props.sessions.kind === "ready") {
    for (const session of props.sessions.value) items.push({ type: "session", id: `session-${session.uid}`, session });
  }
  return items;
}

/**
 * The left tree (DESIGN.md, Library): sources with their status, all tracks, folders, crates and smart crates (each its own icon), the
 * clip store and history. Studio renames (F2), moves (drag, Alt+↑/↓) and deletes (Delete; a hold when the crate holds tracks).
 */
export function SourceTree(props: SourceTreeProps) {
  const { tree, node, onSelect, expanded, onExpanded, edits, renaming, onRenaming, label } = props;
  const [historyOpen, setHistoryOpen] = useState(false);
  const items = useMemo(() => treeItems(props, historyOpen), [props, historyOpen]);
  const focusable = items.filter((item) => item.type !== "heading");
  const selectedId = focusable.find((item) => { const of = nodeOf(item); return of !== null && sameNode(of, node); })?.id ?? "all";
  const [focus, setFocus] = useState<string>(selectedId);
  // The focused row follows a selection made elsewhere (a new crate, "Show in library") and the row being renamed.
  const [followed, setFollowed] = useState({ selectedId, renaming });
  if (followed.selectedId !== selectedId || followed.renaming !== renaming) {
    setFollowed({ selectedId, renaming });
    if (renaming && followed.renaming !== renaming) setFocus(`crate-${renaming}`);
    else if (followed.selectedId !== selectedId) setFocus(selectedId);
  }
  const [over, setOver] = useState<string | null>(null);
  const [holding, setHolding] = useState<string | null>(null);
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const container = useRef<HTMLDivElement>(null);
  const focused = focusable.find((item) => item.id === focus) ?? focusable.find((item) => item.id === selectedId) ?? focusable[0];

  useEffect(() => () => { if (holdTimer.current) clearTimeout(holdTimer.current); }, []);
  useEffect(() => {
    container.current?.querySelector(`[id="tree-${focused?.id}"]`)?.scrollIntoView?.({ block: "nearest" });
  }, [focused?.id]);

  const toggle = (uid: Uid, open?: boolean) => {
    const isOpen = expanded.includes(uid);
    const next = open ?? !isOpen;
    if (next === isOpen) return;
    onExpanded(next ? [...expanded, uid] : expanded.filter((one) => one !== uid));
  };

  const choose = (item: TreeItem) => {
    setFocus(item.id);
    if (item.type === "history") {
      setHistoryOpen((open) => !open);
      return;
    }
    const of = nodeOf(item);
    if (of) onSelect(of);
    if (item.type === "crate" && item.node.kind === "folder") toggle(item.node.uid, true);
  };

  const siblings = (item: Extract<TreeItem, { type: "crate" }>) =>
    tree.kind === "ready" ? tree.value.nodes.filter((one) => one.parent === item.node.parent).sort((a, b) => a.position - b.position) : [];

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget || !focused) return;
    const at = focusable.indexOf(focused);
    const go = (index: number) => {
      event.preventDefault();
      const next = focusable[Math.max(0, Math.min(focusable.length - 1, index))];
      if (next) setFocus(next.id);
    };
    const crate = focused.type === "crate" ? focused : null;
    switch (event.key) {
      case "ArrowDown":
        if (event.altKey && crate && edits) {
          event.preventDefault();
          const list = siblings(crate);
          const position = list.findIndex((one) => one.uid === crate.node.uid);
          if (position < list.length - 1) edits.move(crate.node, crate.node.parent, position + 1);
          return;
        }
        return go(at + 1);
      case "ArrowUp":
        if (event.altKey && crate && edits) {
          event.preventDefault();
          const position = siblings(crate).findIndex((one) => one.uid === crate.node.uid);
          if (position > 0) edits.move(crate.node, crate.node.parent, position - 1);
          return;
        }
        return go(at - 1);
      case "Home": return go(0);
      case "End": return go(focusable.length - 1);
      case "ArrowRight":
        event.preventDefault();
        // Closed: open it. Open: its first child. A leaf: nothing (WAI-ARIA tree pattern).
        if (crate?.node.kind === "folder" && !expanded.includes(crate.node.uid)) return toggle(crate.node.uid, true);
        if (focused.type === "history" && !historyOpen) return setHistoryOpen(true);
        if ((crate?.hasChildren && expanded.includes(crate.node.uid)) || (focused.type === "history" && focusable[at + 1]?.type === "session")) return go(at + 1);
        return undefined;
      case "ArrowLeft":
        event.preventDefault();
        if (crate?.node.kind === "folder" && expanded.includes(crate.node.uid)) return toggle(crate.node.uid, false);
        if (focused.type === "history" && historyOpen) return setHistoryOpen(false);
        if (crate?.node.parent) return setFocus(`crate-${crate.node.parent}`);
        if (focused.type === "session") return setFocus(HISTORY_ROOT);
        return undefined;
      case "Enter":
      case " ":
        event.preventDefault();
        return choose(focused);
      case "F2":
        if (!crate || !edits) return;
        event.preventDefault();
        return onRenaming(crate.node.uid);
      case "Delete":
        if (!crate || !edits || event.repeat) return;
        event.preventDefault();
        if (crate.node.count === 0) return edits.remove(crate.node);
        setHolding(crate.id);
        holdTimer.current = setTimeout(() => {
          holdTimer.current = null;
          setHolding(null);
          edits.remove(crate.node);
        }, HOLD_MS);
        return;
      case "ContextMenu":
      case "F10":
        if (!crate || !edits || (event.key === "F10" && !event.shiftKey)) return;
        event.preventDefault();
        {
          const box = container.current?.querySelector(`[id="tree-${crate.id}"]`)?.getBoundingClientRect();
          edits.menu(crate.node, { x: box ? box.left + 24 : 40, y: box ? box.bottom : 40 });
        }
        return;
      default:
        return undefined;
    }
  };

  const onKeyUp = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Delete" || holding === null) return;
    if (holdTimer.current) clearTimeout(holdTimer.current);
    holdTimer.current = null;
    const item = focusable.find((one) => one.id === holding);
    setHolding(null);
    if (item?.type === "crate") edits?.refuse(`Hold Delete to delete “${item.node.name}” (${item.node.count} tracks)`);
  };

  const onDragOver = (event: DragEvent, item: TreeItem) => {
    if (!edits || item.type !== "crate") return;
    const types = event.dataTransfer.types;
    if (types.includes(LIBRARY_TRACKS_MIME) || (edits && types.includes(CRATE_NODE_MIME))) {
      event.preventDefault();
      event.dataTransfer.dropEffect = types.includes(LIBRARY_TRACKS_MIME) ? "copy" : "move";
      setOver(item.id);
    }
  };

  const onDrop = (event: DragEvent, item: TreeItem) => {
    setOver(null);
    if (item.type !== "crate" || !edits) return;
    event.preventDefault();
    const tracks = readDrag<DraggedLibraryTracks>(event.dataTransfer, LIBRARY_TRACKS_MIME);
    if (tracks) {
      if (item.node.kind === "crate") return edits.addTracks(item.node, tracks.tracks);
      return edits.refuse(item.node.kind === "folder" ? `“${item.node.name}” is a folder: drop songs on a crate inside it` : `“${item.node.name}” is a smart crate: its rules choose its songs`);
    }
    const moved = readDrag<{ uid: Uid }>(event.dataTransfer, CRATE_NODE_MIME);
    if (!moved || moved.uid === item.node.uid || tree.kind !== "ready") return;
    const node = tree.value.nodes.find((one) => one.uid === moved.uid);
    if (!node) return;
    if (item.node.kind === "folder") return edits.move(node, item.node.uid, 0);
    edits.move(node, item.node.parent, item.node.position);
  };

  const row = (item: TreeItem): ReactNode => {
    if (item.type === "heading") return null;
    const of = nodeOf(item);
    const selected = of !== null && sameNode(of, node);
    const common = {
      id: `tree-${item.id}`,
      role: "treeitem" as const,
      "aria-selected": selected,
      "data-focus": focused?.id === item.id || undefined,
      onClick: () => { choose(item); container.current?.focus({ preventScroll: true }); },
    };
    switch (item.type) {
      case "source": {
        const words = lifecycleWords(item.plugin, item.auth);
        return (
          <div key={item.id} {...common} aria-label={`${item.plugin.name}, source, ${words}`} aria-level={1} className="lib-tree-item" data-status={words.replace(/\s/g, "-")}>
            <span className="lib-tree-dot" aria-hidden="true" />
            <span className="lib-tree-name">{item.plugin.name}</span>
            <span className="lib-tree-meta" aria-hidden="true">{words === "ready" ? "" : words}</span>
          </div>
        );
      }
      case "all":
        return <div key={item.id} {...common} aria-level={1} className="lib-tree-item"><Icon name="list" size={15} /><span className="lib-tree-name">All tracks</span></div>;
      case "crate": {
        const open = item.node.kind === "folder" ? expanded.includes(item.node.uid) : undefined;
        const kindWords = item.node.kind === "smart" ? "smart crate" : item.node.kind;
        // A folder counts its crates: the tracks of overlapping crates would add up to a number that is no collection's size.
        const amount = item.node.kind === "folder"
          ? `${item.crates.toLocaleString()} ${item.crates === 1 ? "crate" : "crates"}`
          : `${item.node.count.toLocaleString()} ${item.node.count === 1 ? "track" : "tracks"}`;
        return (
          <div
            key={item.id}
            {...common}
            aria-label={`${item.node.name}, ${kindWords}, ${amount}`}
            aria-level={item.depth + 1}
            aria-expanded={open}
            className="lib-tree-item studio-hold"
            data-kind={item.node.kind}
            data-over={over === item.id || undefined}
            data-holding={holding === item.id || undefined}
            style={{ paddingInlineStart: `calc(var(--studio-space-2) + ${item.depth} * 0.875rem)` }}
            draggable={Boolean(edits) && renaming !== item.node.uid}
            onDragStart={(event) => {
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData(CRATE_NODE_MIME, JSON.stringify({ uid: item.node.uid }));
            }}
            onDragOver={(event) => onDragOver(event, item)}
            onDragLeave={() => setOver((now) => (now === item.id ? null : now))}
            onDrop={(event) => onDrop(event, item)}
            onContextMenu={(event) => {
              if (!edits) return;
              event.preventDefault();
              setFocus(item.id);
              edits.menu(item.node, { x: event.clientX, y: event.clientY });
            }}
          >
            {item.node.kind === "folder" ? <span className="lib-tree-twisty" aria-hidden="true" data-open={open || undefined}>›</span> : null}
            <CrateIcon kind={item.node.kind} />
            {renaming === item.node.uid && edits ? (
              <RenameField name={item.node.name} onDone={(name) => {
                onRenaming(null);
                if (name && name !== item.node.name) edits.rename(item.node, name);
                container.current?.focus({ preventScroll: true });
              }} />
            ) : <span className="lib-tree-name" title={item.node.name}>{item.node.name}</span>}
            <span className="lib-tree-meta" aria-hidden="true">{item.node.kind === "folder" ? amount : item.node.count.toLocaleString()}</span>
            {holding === item.id ? <HoldRing /> : null}
          </div>
        );
      }
      case "clips":
        return (
          <div key={item.id} {...common} aria-label={item.count === null ? "Clips" : `Clips, ${item.count} ${item.count === 1 ? "clip" : "clips"}`} aria-level={1} className="lib-tree-item">
            <Icon name="record" size={13} />
            <span className="lib-tree-name">Clips</span>
            <span className="lib-tree-meta" aria-hidden="true">{item.count === null ? "" : item.count}</span>
          </div>
        );
      case "history":
        return (
          <div key={item.id} {...common} aria-level={1} aria-expanded={historyOpen} className="lib-tree-item">
            <span className="lib-tree-twisty" aria-hidden="true" data-open={historyOpen || undefined}>›</span>
            <ClockIcon />
            <span className="lib-tree-name">History</span>
          </div>
        );
      case "session": {
        const date = new Date(item.session.started_at);
        return (
          <div key={item.id} {...common} aria-level={2} className="lib-tree-item" style={{ paddingInlineStart: "calc(var(--studio-space-2) + 0.875rem)" }}
            aria-label={`${item.session.name}, ${date.toLocaleDateString(undefined, { month: "long", day: "numeric" })}, ${item.session.plays} ${item.session.plays === 1 ? "play" : "plays"}`}>
            <span className="lib-tree-name" title={item.session.name}>{item.session.name}</span>
            <span className="lib-tree-meta" aria-hidden="true">{date.toLocaleDateString(undefined, { month: "short", day: "numeric" })} · {item.session.plays}</span>
          </div>
        );
      }
    }
  };

  return (
    <div
      ref={container}
      className="lib-tree"
      role="tree"
      aria-label={label}
      tabIndex={0}
      aria-activedescendant={focused ? `tree-${focused.id}` : undefined}
      onKeyDown={onKeyDown}
      onKeyUp={onKeyUp}
    >
      {sections(items).map((section) => (
        // The headings are visual only: a tree's groups belong to a treeitem, so the sections are not groups and every top row is level 1.
        <div key={section.id} role="none" className="lib-tree-section">
          <div className="lib-tree-heading section-label" aria-hidden="true">{section.label}</div>
          {section.items.map(row)}
        </div>
      ))}
      {tree.kind === "pending" ? <div className="lib-tree-skeleton" role="status" aria-label="Loading crates"><span className="studio-skeleton studio-skeleton-line" /><span className="studio-skeleton studio-skeleton-line" /></div> : null}
      {tree.kind === "failed" ? (
        <div className="lib-tree-failed" role="alert">
          <span>Crates could not load: {tree.code}</span>
          <button type="button" className="studio-button" onClick={props.onRetry}>Retry</button>
        </div>
      ) : null}
    </div>
  );
}

/** The tree's rows under their headings (Sources, Library); a source row says "source" in its name instead. */
function sections(items: readonly TreeItem[]): readonly { readonly id: string; readonly label: string; readonly items: readonly TreeItem[] }[] {
  const out: { id: string; label: string; items: TreeItem[] }[] = [];
  for (const item of items) {
    if (item.type === "heading") out.push({ id: item.id, label: item.label, items: [] });
    else out[out.length - 1]?.items.push(item);
  }
  return out;
}

function RenameField({ name, onDone }: { name: string; onDone: (name: string | null) => void }) {
  const [text, setText] = useState(name);
  const done = useRef(false);
  const finish = (value: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(value);
  };
  return (
    <input
      className="lib-rename"
      aria-label={`Rename ${name}`}
      value={text}
      maxLength={128}
      ref={(input) => { if (input && document.activeElement !== input && !done.current) { input.focus(); input.select(); } }}
      onChange={(event) => setText(event.target.value)}
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === "Enter") finish(text.trim() || null);
        if (event.key === "Escape") finish(null);
      }}
      onBlur={() => finish(text.trim() || null)}
    />
  );
}
