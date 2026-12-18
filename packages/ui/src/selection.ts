/**
 * The selection of a list or table: selected row keys, the anchor a Shift range starts from and the focused row. Indices are positions in
 * the current order; keys keep a selection across paging and re-sorting.
 */
export interface Selection {
  readonly keys: ReadonlySet<string>;
  readonly anchor: number | null;
  readonly focus: number | null;
}

export const EMPTY_SELECTION: Selection = { keys: new Set(), anchor: null, focus: null };

export type SelectionGesture =
  /** A plain click or Space: only this row. */
  | { readonly kind: "only"; readonly index: number }
  /** Ctrl/Cmd click or Ctrl+Space: add or remove this row. */
  | { readonly kind: "toggle"; readonly index: number }
  /** Shift click or Shift+arrow: from the anchor to this row (Ctrl keeps the rest). */
  | { readonly kind: "range"; readonly index: number; readonly keep?: boolean }
  /** Move focus without changing the selection (Ctrl+arrow). */
  | { readonly kind: "focus"; readonly index: number }
  | { readonly kind: "all"; readonly count: number }
  | { readonly kind: "none" };

/** The selection after a gesture. `keyAt` answers a row's key, or undefined for a row not loaded yet (a range skips it). */
export function applySelection(current: Selection, gesture: SelectionGesture, keyAt: (index: number) => string | undefined): Selection {
  switch (gesture.kind) {
    case "only": {
      const key = keyAt(gesture.index);
      return { keys: new Set(key === undefined ? [] : [key]), anchor: gesture.index, focus: gesture.index };
    }
    case "toggle": {
      const key = keyAt(gesture.index);
      const keys = new Set(current.keys);
      if (key !== undefined) {
        if (keys.has(key)) keys.delete(key);
        else keys.add(key);
      }
      return { keys, anchor: gesture.index, focus: gesture.index };
    }
    case "range": {
      const anchor = current.anchor ?? gesture.index;
      const keys = new Set(gesture.keep ? current.keys : []);
      const [from, to] = anchor <= gesture.index ? [anchor, gesture.index] : [gesture.index, anchor];
      for (let index = from; index <= to; index += 1) {
        const key = keyAt(index);
        if (key !== undefined) keys.add(key);
      }
      return { keys, anchor, focus: gesture.index };
    }
    case "focus":
      return { ...current, focus: gesture.index };
    case "all": {
      const keys = new Set<string>();
      for (let index = 0; index < gesture.count; index += 1) {
        const key = keyAt(index);
        if (key !== undefined) keys.add(key);
      }
      return { keys, anchor: current.anchor, focus: current.focus };
    }
    case "none":
      return { keys: new Set(), anchor: null, focus: current.focus };
  }
}
