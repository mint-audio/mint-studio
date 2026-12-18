import { useEffect, useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Glyph } from "./Glyph";
import { focusables, useDismiss } from "./layer";
import "./dialog.css";

export interface DialogProps {
  readonly open: boolean;
  /** Escape, the close button, or (with `closeOnOutside`) a press on the scrim. */
  readonly onClose: () => void;
  readonly title: string;
  /** One line under the title; also the dialog's accessible description. */
  readonly description?: string;
  readonly children: ReactNode;
  /** Actions along the bottom edge (Cancel, the primary action last). */
  readonly footer?: ReactNode;
  /** `dialog` centred; `sheet` full height from the right edge (Setup, Export, Settings, Plugins, Theme). */
  readonly variant?: "dialog" | "sheet";
  readonly width?: "narrow" | "regular" | "wide";
  /** A press on the scrim closes it. Off by default, so staged work is not lost to a stray click. */
  readonly closeOnOutside?: boolean;
}

/**
 * A modal dialog or sheet (`role="dialog"`, `aria-modal`). **Studio only**: Booth never opens one (DESIGN.md, Booth rules: no modal
 * dialogs), so callers render it only in the Studio workspace. While open the rest of the window is `inert`, Tab cycles inside it,
 * Escape closes the newest layer first, and focus returns to what had it when the dialog opened.
 */
export function Dialog({ open, onClose, title, description, children, footer, variant = "dialog", width = "regular", closeOnOutside = false }: DialogProps) {
  const id = useId();
  const panel = useRef<HTMLDivElement>(null);
  const host = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLElement | null>(null);

  useDismiss({
    open,
    layer: panel,
    onDismiss: (reason) => { if (reason === "escape" || closeOnOutside) onClose(); },
  });

  useEffect(() => {
    if (!open) return;
    opener.current = document.activeElement as HTMLElement | null;
    const element = panel.current;
    const own = host.current;
    const quiet = Array.from(document.body.children).filter((child): child is HTMLElement => child instanceof HTMLElement && child !== own && !child.hasAttribute("inert"));
    for (const child of quiet) child.setAttribute("inert", "");
    if (element) (focusables(element).find((item) => !item.classList.contains("studio-dialog-close")) ?? element).focus({ preventScroll: true });
    return () => {
      for (const child of quiet) child.removeAttribute("inert");
      opener.current?.focus({ preventScroll: true });
    };
  }, [open]);

  if (!open) return null;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab" || !panel.current) return;
    const items = focusables(panel.current);
    if (items.length === 0) {
      event.preventDefault();
      return;
    }
    const first = items[0]!;
    const last = items[items.length - 1]!;
    if (event.shiftKey && (document.activeElement === first || document.activeElement === panel.current)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return createPortal(
    <div ref={host} className="studio-dialog-host" data-variant={variant}>
      <div className="studio-dialog-scrim" aria-hidden="true" />
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        aria-describedby={description ? `${id}-description` : undefined}
        tabIndex={-1}
        className="studio-dialog"
        data-variant={variant}
        data-width={width}
        onKeyDown={onKeyDown}
      >
        <header className="studio-dialog-header">
          <div className="studio-dialog-heading">
            <h2 id={`${id}-title`} className="studio-dialog-title">{title}</h2>
            {description ? <p id={`${id}-description`} className="studio-dialog-description">{description}</p> : null}
          </div>
          <button type="button" className="studio-button studio-button-ghost studio-dialog-close" aria-label={`Close ${title}`} data-hint={`Close ${title}`} onClick={onClose}>
            <Glyph name="close" size={16} />
          </button>
        </header>
        <div className="studio-dialog-body">{children}</div>
        {footer ? <footer className="studio-dialog-footer">{footer}</footer> : null}
      </div>
    </div>,
    document.body,
  );
}

/** A sheet: a `Dialog` from the right edge, full height. */
export function Sheet(props: Omit<DialogProps, "variant">) {
  return <Dialog {...props} variant="sheet" />;
}
