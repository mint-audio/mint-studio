import { createContext, useContext, type ReactNode } from "react";

/**
 * Set by the workspace around docked panels: the dock already makes each group a region named by its panel and each body a tab panel,
 * so a docked body is a named group, not a third landmark with the same name. Outside the dock (a panel on its own) the body is the region.
 */
export const DockedPanel = createContext(false);

/** The focusable, named body of a panel: F6 moves focus between these (DESIGN.md, Accessibility). */
export function PanelBody({ label, children, className }: { label: string; children: ReactNode; className?: string }) {
  const docked = useContext(DockedPanel);
  return (
    <section className={`panel-body ${className ?? ""}`} role={docked ? "group" : undefined} aria-label={label} tabIndex={-1} data-panel-body>
      {children}
    </section>
  );
}
