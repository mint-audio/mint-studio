import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactElement, type ReactNode } from "react";
import { HoldRing, useHold } from "./HoldButton";
import { Glyph } from "./Glyph";
import { Kbd } from "./Kbd";
import { type Anchor, type Placement } from "./layer";
import { Popover, usePopoverShown, type DismissReason } from "./Popover";
import "./menu.css";

export interface MenuAction {
  readonly kind?: "action";
  readonly id: string;
  readonly label: string;
  /** The default key, printed on the right ("Ctrl+K"). */
  readonly shortcut?: string | undefined;
  /** The registry command it runs: the hint bar reads it from `data-command`. */
  readonly command?: string | undefined;
  /** What the hint bar says on hover or focus; defaults to the label. */
  readonly hint?: string | undefined;
  readonly disabled?: boolean | undefined;
  /** Why it is disabled, said in the hint bar and as the item's description. */
  readonly disabledReason?: string | undefined;
  /** Destructive: drawn in `danger` with a warning mark. */
  readonly danger?: boolean | undefined;
  /** A checkable item: `menuitemcheckbox`, or `menuitemradio` when `radio` is set. */
  readonly checked?: boolean | undefined;
  /** One of a set of exclusive choices (`menuitemradio`); the set is the run of radio items between separators or headings. */
  readonly radio?: boolean | undefined;
  /** Runs only after an 800 ms hold (DESIGN.md, Hold to confirm). */
  readonly hold?: boolean | undefined;
  /** A decorative mark before the label: a swatch, a deck chip. A checked item with a mark shows its check on the right. */
  readonly mark?: ReactNode;
  /** A submenu, opened with → or a click. */
  readonly items?: readonly MenuEntry[] | undefined;
  readonly onSelect?: (() => void) | undefined;
}

export type MenuEntry = MenuAction | { readonly kind: "separator"; readonly id: string } | { readonly kind: "heading"; readonly id: string; readonly label: string };

const isAction = (entry: MenuEntry): entry is MenuAction => entry.kind === undefined || entry.kind === "action";

export interface MenuProps {
  readonly open: boolean;
  readonly anchor: Anchor | null;
  /** Called once the menu should go: a choice, Escape, a press outside, or Tab. */
  readonly onClose: (reason: DismissReason | "select") => void;
  readonly label: string;
  readonly items: readonly MenuEntry[];
  readonly placement?: Placement;
  /** Booth: every row at least 44 px (DESIGN.md, Booth rules). */
  readonly large?: boolean;
  /** Which item has focus on open. */
  readonly focus?: "first" | "last";
}

/**
 * A non-modal menu (`role="menu"`). ↑/↓, Home and End move (disabled items too, so their reason can be read); typing jumps by label;
 * Enter or Space runs; → or Enter opens a submenu and ← or Escape closes it; Tab closes the whole menu.
 */
export function Menu({ open, anchor, onClose, label, items, placement = "bottom-start", large, focus = "first" }: MenuProps) {
  return (
    <Popover open={open} anchor={anchor} onClose={onClose} label={label} role="menu" placement={placement} initialFocus="none" large={large ?? false} className="studio-menu">
      <MenuList items={items} focus={focus} onDone={() => onClose("select")} onBack={null} large={large ?? false} />
    </Popover>
  );
}

interface MenuListProps {
  readonly items: readonly MenuEntry[];
  readonly focus: "first" | "last";
  /** A choice ran: every level closes. */
  readonly onDone: () => void;
  /** ← in a submenu: back to its parent item. Null at the top level. */
  readonly onBack: (() => void) | null;
  readonly large: boolean;
}

function MenuList({ items, focus, onDone, onBack, large }: MenuListProps) {
  const actions = items.filter(isAction);
  const [active, setActive] = useState(() => (focus === "last" ? actions.length - 1 : 0));
  const [submenu, setSubmenu] = useState<{ readonly index: number; readonly element: HTMLElement } | null>(null);
  const refs = useRef<(HTMLElement | null)[]>([]);
  const typed = useRef({ text: "", at: 0 });
  // The popover is hidden while it is measured and a browser ignores focus() on a hidden element: wait until it shows.
  const shown = usePopoverShown();

  useEffect(() => {
    if (shown && !submenu) refs.current[active]?.focus({ preventScroll: false });
  }, [active, submenu, shown]);

  const openSubmenu = (index: number) => {
    const element = refs.current[index];
    if (element && actions[index]?.items && !actions[index].disabled) setSubmenu({ index, element });
  };

  const run = (index: number) => {
    const action = actions[index];
    if (!action || action.disabled) return;
    if (action.items) return openSubmenu(index);
    action.onSelect?.();
    onDone();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (submenu) return;
    const count = actions.length;
    const move = (to: number) => setActive(((to % count) + count) % count);
    const keys: Record<string, () => void> = {
      ArrowDown: () => move(active + 1),
      ArrowUp: () => move(active - 1),
      Home: () => move(0),
      End: () => move(count - 1),
      ArrowRight: () => openSubmenu(active),
      ArrowLeft: () => onBack?.(),
    };
    const handler = keys[event.key];
    if (handler) {
      event.preventDefault();
      event.stopPropagation();
      handler();
      return;
    }
    if (event.key === "Escape" && onBack) {
      event.preventDefault();
      event.stopPropagation();
      onBack();
      return;
    }
    if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey && event.key !== " ") {
      const now = Date.now();
      typed.current = { text: (now - typed.current.at < 700 ? typed.current.text : "") + event.key.toLowerCase(), at: now };
      const order = actions.map((_, offset) => (active + offset + (typed.current.text.length === 1 ? 1 : 0)) % count);
      const found = order.find((index) => actions[index]!.label.toLowerCase().startsWith(typed.current.text));
      if (found !== undefined) setActive(found);
    }
  };

  let actionIndex = -1;
  return (
    <div className="studio-menu-list" onKeyDown={onKeyDown} data-size={large ? "booth" : undefined}>
      {items.map((entry) => {
        if (entry.kind === "separator") return <div key={entry.id} role="separator" className="studio-menu-separator" />;
        if (entry.kind === "heading") return <div key={entry.id} role="presentation" className="studio-menu-heading">{entry.label}</div>;
        actionIndex += 1;
        const index = actionIndex;
        return (
          <MenuItemRow
            key={entry.id}
            action={entry}
            itemRef={(element) => { refs.current[index] = element; }}
            focused={index === active}
            expanded={submenu?.index === index}
            onFocus={() => setActive(index)}
            onRun={() => run(index)}
            onHoldDone={() => { entry.onSelect?.(); onDone(); }}
          />
        );
      })}
      {submenu ? (
        <Popover
          open
          anchor={submenu.element}
          onClose={(reason) => { setSubmenu(null); if (reason === "tab") onDone(); }}
          label={actions[submenu.index]?.label ?? ""}
          role="menu"
          placement="right-start"
          initialFocus="none"
          large={large}
          className="studio-menu"
        >
          <MenuList items={actions[submenu.index]?.items ?? []} focus="first" onDone={onDone} onBack={() => setSubmenu(null)} large={large} />
        </Popover>
      ) : null}
    </div>
  );
}

interface MenuItemRowProps {
  readonly action: MenuAction;
  readonly itemRef: (element: HTMLElement | null) => void;
  readonly focused: boolean;
  readonly expanded: boolean;
  readonly onFocus: () => void;
  readonly onRun: () => void;
  readonly onHoldDone: () => void;
}

function MenuItemRow({ action, itemRef, focused, expanded, onFocus, onRun, onHoldDone }: MenuItemRowProps) {
  const reasonId = useId();
  const hold = useHold({ required: Boolean(action.hold), onConfirm: onHoldDone, disabled: action.disabled });
  const role = action.checked === undefined ? "menuitem" : action.radio ? "menuitemradio" : "menuitemcheckbox";
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (action.hold && !action.items) {
      hold.props.onKeyDown(event);
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      event.stopPropagation();
      onRun();
    }
  };
  const holdProps = action.hold && !action.items ? hold.props : null;
  return (
    <div
      ref={itemRef}
      role={role}
      tabIndex={focused ? 0 : -1}
      className="studio-menu-item studio-hold"
      aria-disabled={action.disabled || undefined}
      aria-checked={action.checked}
      aria-haspopup={action.items ? "menu" : undefined}
      aria-expanded={action.items ? expanded : undefined}
      aria-describedby={action.disabled && action.disabledReason ? reasonId : undefined}
      aria-description={action.hold ? "Hold to confirm" : undefined}
      data-hint={action.hint ?? action.label}
      data-hint-disabled={action.disabledReason}
      data-command={action.command}
      data-danger={action.danger || undefined}
      data-holding={hold.holding || undefined}
      onFocus={onFocus}
      onPointerEnter={(event) => event.currentTarget.focus()}
      onPointerDown={holdProps?.onPointerDown}
      onPointerUp={holdProps?.onPointerUp}
      onPointerLeave={holdProps?.onPointerLeave}
      onPointerCancel={holdProps?.onPointerCancel}
      onKeyUp={holdProps?.onKeyUp}
      onBlur={holdProps?.onBlur}
      onKeyDown={onKeyDown}
      onClick={(event: MouseEvent) => {
        event.stopPropagation();
        if (!holdProps) onRun();
      }}
    >
      <span className="studio-menu-mark" aria-hidden="true">
        {action.mark ?? (action.checked !== undefined ? (action.checked ? <Glyph name="check" /> : null) : action.danger ? <Glyph name="warning" /> : null)}
      </span>
      <span className="studio-menu-label">{action.label}</span>
      {action.disabled && action.disabledReason ? <span id={reasonId} className="studio-menu-reason">{action.disabledReason}</span> : null}
      {action.mark !== undefined && action.checked ? <span className="studio-menu-detail studio-menu-check" aria-hidden="true"><Glyph name="check" /></span> : null}
      {action.hold ? <span className="studio-menu-detail">Hold</span> : null}
      {action.shortcut ? <Kbd keys={action.shortcut} className="studio-menu-detail" /> : null}
      {action.items ? <span className="studio-menu-detail" aria-hidden="true"><Glyph name="chevron-right" /></span> : null}
      {action.hold ? <HoldRing /> : null}
    </div>
  );
}

export interface MenuButtonProps {
  readonly label: string;
  readonly items: readonly MenuEntry[];
  /** The button's content; its accessible name is `label` unless the content says it. */
  readonly children: ReactNode;
  readonly className?: string;
  readonly placement?: Placement;
  readonly large?: boolean;
  readonly disabled?: boolean;
  readonly hint?: string;
}

/** A button that opens a menu: Enter, Space or ↓ open on the first item, ↑ on the last. */
export function MenuButton({ label, items, children, className, placement, large, disabled, hint }: MenuButtonProps) {
  const [open, setOpen] = useState<"first" | "last" | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button
        ref={button}
        type="button"
        className={className ?? "studio-button"}
        aria-haspopup="menu"
        aria-expanded={open !== null}
        aria-label={label}
        data-hint={hint ?? label}
        disabled={disabled}
        onClick={() => setOpen((now) => (now ? null : "first"))}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setOpen(event.key === "ArrowDown" ? "first" : "last");
          }
        }}
      >
        {children}
      </button>
      <Menu
        open={open !== null}
        anchor={button.current}
        onClose={(reason) => { setOpen(null); if (reason === "select") button.current?.focus(); }}
        label={label}
        items={items}
        focus={open ?? "first"}
        large={large ?? false}
        {...(placement ? { placement } : {})}
      />
    </>
  );
}

export interface ContextMenuState {
  /** Spread on the element that owns the menu. */
  readonly props: {
    readonly onContextMenu: (event: MouseEvent<HTMLElement>) => void;
    readonly onKeyDown: (event: KeyboardEvent<HTMLElement>) => void;
  };
  readonly menu: ReactElement | null;
}

/**
 * A context menu for an element: right click opens it at the pointer, and Shift+F10 or the Menu key open it at the element, so every
 * action reachable by right click is reachable by keyboard. Focus returns where it was when the menu closes.
 */
export function useContextMenu(label: string, items: readonly MenuEntry[] | (() => readonly MenuEntry[]), options: { readonly large?: boolean } = {}): ContextMenuState {
  const [at, setAt] = useState<{ readonly anchor: Anchor; readonly items: readonly MenuEntry[]; readonly back: HTMLElement | null } | null>(null);
  const resolve = useCallback(() => (typeof items === "function" ? items() : items), [items]);
  return {
    props: {
      onContextMenu: (event) => {
        event.preventDefault();
        setAt({ anchor: { x: event.clientX, y: event.clientY }, items: resolve(), back: document.activeElement as HTMLElement | null });
      },
      onKeyDown: (event) => {
        if (!((event.shiftKey && event.key === "F10") || event.key === "ContextMenu")) return;
        event.preventDefault();
        const target = event.target as HTMLElement;
        setAt({ anchor: target, items: resolve(), back: target });
      },
    },
    menu: at ? (
      <Menu
        open
        anchor={at.anchor}
        label={label}
        items={at.items}
        large={options.large ?? false}
        onClose={(reason) => {
          const back = at.back;
          setAt(null);
          if (reason !== "outside") back?.focus();
        }}
      />
    ) : null,
  };
}

/** Wraps content with a context menu (see `useContextMenu`). */
export function ContextMenu({ label, items, children, large, className }: { readonly label: string; readonly items: readonly MenuEntry[]; readonly children: ReactNode; readonly large?: boolean; readonly className?: string }) {
  const { props, menu } = useContextMenu(label, items, { large: large ?? false });
  return (
    <div className={className ?? "studio-context"} {...props}>
      {children}
      {menu}
    </div>
  );
}
