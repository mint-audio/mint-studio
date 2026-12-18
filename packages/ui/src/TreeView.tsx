import { useMemo, useRef, useState, type DragEvent, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { Glyph, type GlyphName } from "./Glyph";
import "./tree.css";

export interface TreeNode {
  readonly id: string;
  readonly label: string;
  readonly icon?: GlyphName | undefined;
  /** Muted text after the label: a count, a status ("Signed out"). */
  readonly detail?: string | undefined;
  /** Present (even empty) makes the node expandable. */
  readonly children?: readonly TreeNode[] | undefined;
  readonly disabled?: boolean | undefined;
}

/** What a drop on a node would do: allowed, or refused with the reason the hint bar shows ("Smart crates fill themselves"). */
export type DropAnswer = true | { readonly refused: string };

export interface TreeViewProps {
  /** Accessible name of the tree ("Library"). */
  readonly label: string;
  readonly nodes: readonly TreeNode[];
  readonly selected: string | null;
  readonly onSelect: (node: TreeNode) => void;
  readonly expanded: ReadonlySet<string>;
  readonly onExpandedChange: (expanded: ReadonlySet<string>) => void;
  /** Double click or Enter on a selected node (open it, load it). */
  readonly onActivate?: ((node: TreeNode) => void) | undefined;
  /** Whether what is being dragged may land on a node; absent, the tree takes no drops. */
  readonly canDrop?: ((node: TreeNode, event: DragEvent<HTMLElement>) => DropAnswer) | undefined;
  readonly onDrop?: ((node: TreeNode, event: DragEvent<HTMLElement>) => void) | undefined;
  /** Told a refused drop's reason as it hovers, for the hint bar. */
  readonly onDropRefused?: ((reason: string) => void) | undefined;
  /** Keys the tree does not handle itself (F2 rename, Delete, Alt+↑/↓ move, Shift+F10 menu). */
  readonly onItemKeyDown?: ((node: TreeNode, event: KeyboardEvent<HTMLElement>) => void) | undefined;
  readonly onItemContextMenu?: ((node: TreeNode, event: MouseEvent<HTMLElement>) => void) | undefined;
  /** Replaces a node's label (an inline rename field). */
  readonly renderLabel?: ((node: TreeNode) => ReactNode) | undefined;
  readonly size?: "studio" | "booth";
}

interface Row {
  readonly node: TreeNode;
  readonly level: number;
  readonly position: number;
  readonly siblings: number;
  readonly parent: string | null;
}

function visibleRows(nodes: readonly TreeNode[], expanded: ReadonlySet<string>, level = 1, parent: string | null = null, out: Row[] = []): Row[] {
  nodes.forEach((node, index) => {
    out.push({ node, level, position: index + 1, siblings: nodes.length, parent });
    if (node.children && expanded.has(node.id)) visibleRows(node.children, expanded, level + 1, node.id, out);
  });
  return out;
}

/**
 * A tree (`role="tree"`, flat `treeitem`s with level, position and set size). ↑/↓ move, → opens or goes to the first child, ← closes or
 * goes to the parent, Home/End, `*` opens the siblings, typing jumps by label; Enter or Space selects (Enter again activates). Nodes are
 * drop targets when `canDrop` says so; a refused drop shows its reason instead of silently doing nothing.
 */
export function TreeView({ label, nodes, selected, onSelect, expanded, onExpandedChange, onActivate, canDrop, onDrop, onDropRefused, onItemKeyDown, onItemContextMenu, renderLabel, size = "studio" }: TreeViewProps) {
  const rows = useMemo(() => visibleRows(nodes, expanded), [nodes, expanded]);
  const [focusId, setFocusId] = useState<string | null>(null);
  const [drop, setDrop] = useState<{ readonly id: string; readonly ok: boolean } | null>(null);
  const refs = useRef(new Map<string, HTMLDivElement>());
  const typed = useRef({ text: "", at: 0 });
  const focusIndex = Math.max(0, rows.findIndex((row) => row.node.id === (focusId ?? selected)));

  const moveTo = (index: number) => {
    const row = rows[index];
    if (!row) return;
    setFocusId(row.node.id);
    refs.current.get(row.node.id)?.focus();
  };
  const setOpen = (id: string, open: boolean) => {
    if (expanded.has(id) === open) return;
    const next = new Set(expanded);
    if (open) next.add(id);
    else next.delete(id);
    onExpandedChange(next);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>, row: Row, index: number) => {
    const { node } = row;
    const isOpen = expanded.has(node.id);
    const keys: Record<string, () => void> = {
      ArrowDown: () => moveTo(Math.min(rows.length - 1, index + 1)),
      ArrowUp: () => moveTo(Math.max(0, index - 1)),
      Home: () => moveTo(0),
      End: () => moveTo(rows.length - 1),
      ArrowRight: () => {
        if (!node.children) return;
        if (!isOpen) setOpen(node.id, true);
        else if (node.children.length > 0) moveTo(index + 1);
      },
      ArrowLeft: () => {
        if (node.children && isOpen) setOpen(node.id, false);
        else if (row.parent) moveTo(rows.findIndex((one) => one.node.id === row.parent));
      },
      Enter: () => {
        if (node.disabled) return;
        if (selected === node.id && onActivate) onActivate(node);
        else onSelect(node);
      },
      " ": () => { if (!node.disabled) onSelect(node); },
      "*": () => {
        const next = new Set(expanded);
        for (const one of rows) if (one.parent === row.parent && one.node.children) next.add(one.node.id);
        onExpandedChange(next);
      },
    };
    const handler = !event.altKey && !event.ctrlKey && !event.metaKey ? keys[event.key] : undefined;
    if (handler) {
      event.preventDefault();
      event.stopPropagation();
      handler();
      return;
    }
    onItemKeyDown?.(node, event);
    if (event.defaultPrevented || event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey) return;
    const now = Date.now();
    typed.current = { text: (now - typed.current.at < 700 ? typed.current.text : "") + event.key.toLowerCase(), at: now };
    const order = rows.map((_, offset) => (index + offset + (typed.current.text.length === 1 ? 1 : 0)) % rows.length);
    const found = order.find((at) => rows[at]!.node.label.toLowerCase().startsWith(typed.current.text));
    if (found !== undefined) moveTo(found);
  };

  const dragOver = (event: DragEvent<HTMLDivElement>, node: TreeNode) => {
    if (!canDrop) return;
    const answer = canDrop(node, event);
    if (answer === true) {
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
    } else {
      event.dataTransfer.dropEffect = "none";
      if (drop?.id !== node.id) onDropRefused?.(answer.refused);
    }
    if (drop?.id !== node.id || drop.ok !== (answer === true)) setDrop({ id: node.id, ok: answer === true });
  };

  return (
    <div role="tree" aria-label={label} className="studio-tree" data-size={size}>
      {rows.map((row, index) => {
        const { node } = row;
        const isOpen = node.children ? expanded.has(node.id) : undefined;
        const dropState = drop?.id === node.id ? (drop.ok ? "ok" : "refused") : undefined;
        return (
          <div
            key={node.id}
            ref={(element) => { if (element) refs.current.set(node.id, element); else refs.current.delete(node.id); }}
            role="treeitem"
            aria-level={row.level}
            aria-posinset={row.position}
            aria-setsize={row.siblings}
            aria-expanded={isOpen}
            aria-selected={selected === node.id}
            aria-disabled={node.disabled || undefined}
            tabIndex={index === focusIndex ? 0 : -1}
            className="studio-tree-item"
            style={{ paddingInlineStart: `calc(${row.level - 1} * 1rem + var(--studio-space-1))` }}
            data-drop={dropState}
            data-hint={node.detail ? `${node.label} · ${node.detail}` : node.label}
            onFocus={() => setFocusId(node.id)}
            onClick={() => { if (!node.disabled) onSelect(node); }}
            onDoubleClick={() => { if (!node.disabled && onActivate) onActivate(node); }}
            onKeyDown={(event) => onKeyDown(event, row, index)}
            onContextMenu={onItemContextMenu ? (event) => onItemContextMenu(node, event) : undefined}
            onDragEnter={canDrop ? (event) => dragOver(event, node) : undefined}
            onDragOver={canDrop ? (event) => dragOver(event, node) : undefined}
            onDragLeave={canDrop ? (event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDrop(null); } : undefined}
            onDrop={canDrop ? (event) => {
              setDrop(null);
              if (canDrop(node, event) !== true) return;
              event.preventDefault();
              onDrop?.(node, event);
            } : undefined}
          >
            <span
              className="studio-tree-twisty"
              aria-hidden="true"
              onClick={node.children ? (event) => { event.stopPropagation(); setOpen(node.id, !isOpen); } : undefined}
            >
              {node.children ? <Glyph name={isOpen ? "chevron-down" : "chevron-right"} size={12} /> : null}
            </span>
            {node.icon ? <Glyph name={node.icon} size={15} className="studio-tree-icon" /> : null}
            <span className="studio-tree-label">{renderLabel ? renderLabel(node) : node.label}</span>
            {node.detail ? <span className="studio-tree-detail">{node.detail}</span> : null}
          </div>
        );
      })}
    </div>
  );
}
