import type { ReactNode } from "react";

/** The focusable, named body of a panel: F6 moves focus between these (DESIGN.md, Accessibility). */
export function PanelBody({ label, children, className }: { label: string; children: ReactNode; className?: string }) {
  return (
    <section className={`panel-body ${className ?? ""}`} aria-label={label} tabIndex={-1} data-panel-body>
      {children}
    </section>
  );
}
