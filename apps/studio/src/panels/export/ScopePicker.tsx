import { StateBlock } from "@mint-studio/ui";
import { useEffect, useMemo, useState } from "react";
import { LibraryError, type CrateNode, type Uid } from "../../bridge/library";
import { Icon } from "../../components/Icon";
import { useServices, useStore } from "../../services";
import type { ScopeChoice } from "./exportForm";

type TreeLoad = { readonly state: "pending" } | { readonly state: "ready"; readonly nodes: readonly CrateNode[] } | { readonly state: "failed"; readonly code: string; readonly message: string };

/** The crate tree, kept fresh on `library.changed` with `crates`. */
export function useCrateTree(): [TreeLoad, () => void] {
  const { library } = useServices();
  const [revision, setRevision] = useState(0);
  const [tree, setTree] = useState<TreeLoad>({ state: "pending" });
  useEffect(() => library.subscribe((event) => {
    if (event.type === "library.changed" && (event.external || event.areas?.includes("crates"))) setRevision((at) => at + 1);
  }), [library]);
  useEffect(() => {
    let live = true;
    library.cratesTree().then(
      (answer) => live && setTree({ state: "ready", nodes: answer.nodes }),
      (error: unknown) => live && setTree(error instanceof LibraryError
        ? { state: "failed", code: error.code, message: error.message } : { state: "failed", code: "internal", message: String(error) }),
    );
    return () => { live = false; };
  }, [library, revision]);
  return [tree, () => setRevision((at) => at + 1)];
}

interface Row {
  readonly node: CrateNode;
  readonly depth: number;
}

/** Depth-first in sibling order, as the library's tree shows it. */
export function flattenTree(nodes: readonly CrateNode[]): Row[] {
  const children = new Map<Uid | null, CrateNode[]>();
  for (const node of nodes) children.set(node.parent, [...(children.get(node.parent) ?? []), node]);
  const out: Row[] = [];
  const walk = (parent: Uid | null, depth: number) => {
    for (const node of [...(children.get(parent) ?? [])].sort((a, b) => a.position - b.position)) {
      out.push({ node, depth });
      walk(node.uid, depth + 1);
    }
  };
  walk(null, 0);
  return out;
}

const KIND_ICON = { folder: "folder", crate: "list", smart: "bolt" } as const;
const KIND_LABEL = { folder: "Folder", crate: "Crate", smart: "Smart crate" } as const;

interface ScopePickerProps {
  readonly name: string;
  readonly legend: string;
  readonly choice: ScopeChoice;
  readonly nodes: readonly Uid[];
  readonly onChange: (choice: ScopeChoice, nodes: readonly Uid[]) => void;
  /** rekordbox XML export takes everything or crate-tree nodes; club export also takes tracks. */
  readonly allowTracks: boolean;
  readonly disabled?: boolean;
}

/** Everything, ticked crates and folders, or the tracks selected in the library. */
export function ScopePicker({ name, legend, choice, nodes, onChange, allowTracks, disabled = false }: ScopePickerProps) {
  const { view } = useServices();
  const selected = useStore(view, (state) => state.selection.tracks);
  const [tree, retry] = useCrateTree();
  const rows = useMemo(() => (tree.state === "ready" ? flattenTree(tree.nodes) : []), [tree]);
  const ticked = new Set(nodes);
  const parentOf = useMemo(() => new Map(rows.map((row) => [row.node.uid, row.node.parent])), [rows]);
  const covered = (uid: Uid): boolean => {
    for (let parent = parentOf.get(uid) ?? null; parent; parent = parentOf.get(parent) ?? null) if (ticked.has(parent)) return true;
    return false;
  };
  const toggle = (uid: Uid, on: boolean) => onChange("nodes", on ? [...nodes, uid] : nodes.filter((one) => one !== uid));

  return (
    <fieldset className="export-scope" disabled={disabled}>
      <legend className="section-label">{legend}</legend>
      <div className="export-segments" role="radiogroup" aria-label={legend}>
        <label className="export-segment">
          <input type="radio" name={name} checked={choice === "all"} onChange={() => onChange("all", nodes)} />
          <span>Whole library</span>
        </label>
        <label className="export-segment">
          <input type="radio" name={name} checked={choice === "nodes"} onChange={() => onChange("nodes", nodes)} />
          <span>Crates and folders{nodes.length > 0 ? ` (${nodes.length})` : ""}</span>
        </label>
        {allowTracks ? (
          <label className="export-segment" title={selected.length === 0 ? "Select tracks in the library first" : undefined}>
            <input type="radio" name={name} checked={choice === "tracks"} disabled={selected.length === 0 && choice !== "tracks"} onChange={() => onChange("tracks", nodes)} />
            <span>Selected tracks ({selected.length})</span>
          </label>
        ) : null}
      </div>
      {allowTracks ? null : <p className="export-note">rekordbox XML exports the whole collection or chosen crates and folders with their playlists.</p>}
      {choice === "nodes" ? (
        tree.state === "pending" ? (
          <div className="export-tree" role="status" aria-label="Loading crates" data-state="pending">
            {Array.from({ length: 5 }, (_, at) => <span key={at} className="studio-skeleton export-skeleton-row" aria-hidden="true" />)}
          </div>
        ) : tree.state === "failed" ? (
          <StateBlock kind="failed" title={`Library: ${tree.code}`} detail={`The crates could not be read. ${tree.message}`}>
            <button type="button" className="studio-button" onClick={retry}>Retry</button>
          </StateBlock>
        ) : rows.length === 0 ? (
          <StateBlock kind="empty" title="No crates yet" detail="Make crates or folders in the library, or export the whole library." />
        ) : (
          <ul className="export-tree" aria-label="Crates and folders">
            {rows.map(({ node, depth }) => {
              const inside = covered(node.uid);
              return (
                <li key={node.uid} style={{ paddingLeft: `calc(${depth} * var(--studio-space-4))` }}>
                  <label className="export-tree-row" data-covered={inside || undefined}>
                    <input type="checkbox" checked={ticked.has(node.uid) || inside} disabled={inside} onChange={(event) => toggle(node.uid, event.target.checked)} />
                    <Icon name={KIND_ICON[node.kind]} size={16} />
                    <span className="export-tree-name" title={node.name}>{node.name}</span>
                    <span className="visually-hidden">, {KIND_LABEL[node.kind]}{inside ? ", included by its folder" : ""}</span>
                    {node.kind === "folder" ? null : <span className="export-tree-count">{node.count}</span>}
                  </label>
                </li>
              );
            })}
          </ul>
        )
      ) : null}
    </fieldset>
  );
}
