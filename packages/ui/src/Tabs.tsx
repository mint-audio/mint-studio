import { useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { rovingTarget } from "./roving";
import "./tabs.css";

export interface TabSpec<Id extends string> {
  readonly id: Id;
  readonly label: string;
  /** A count or status beside the label ("3", "Failed"); spoken as part of the tab's name. */
  readonly badge?: string | undefined;
  readonly disabled?: boolean;
  readonly disabledReason?: string;
}

export interface TabsProps<Id extends string> {
  /** Accessible name of the tab list. */
  readonly label: string;
  readonly tabs: readonly TabSpec<Id>[];
  readonly value: Id;
  readonly onChange: (id: Id) => void;
  /** The selected tab's panel. Only it is mounted: a hidden tab keeps no subscriptions (DESIGN.md, Canvas performance). */
  readonly children: (id: Id) => ReactNode;
  readonly size?: "studio" | "booth";
  readonly className?: string;
}

/**
 * Tabs (`tablist`, `tab`, `tabpanel`) with automatic activation: ←/→, Home and End move and select. One tab stop on the list, then the
 * panel. The selected tab is underlined and bold as well as coloured.
 */
export function Tabs<Id extends string>({ label, tabs, value, onChange, children, size = "studio", className }: TabsProps<Id>) {
  const base = useId();
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const selected = Math.max(0, tabs.findIndex((tab) => tab.id === value));
  const isDisabled = (index: number) => Boolean(tabs[index]?.disabled);
  const tabId = (id: string) => `${base}-tab-${id}`;
  const panelId = `${base}-panel`;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const to = rovingTarget(event, selected, tabs.length, isDisabled, "horizontal");
    if (to === null) return;
    event.preventDefault();
    refs.current[to]?.focus();
    onChange(tabs[to]!.id);
  };

  return (
    <div className={`studio-tabs${className ? ` ${className}` : ""}`} data-size={size}>
      <div role="tablist" aria-label={label} className="studio-tablist" onKeyDown={onKeyDown}>
        {tabs.map((tab, index) => (
          <button
            key={tab.id}
            ref={(element) => { refs.current[index] = element; }}
            id={tabId(tab.id)}
            type="button"
            role="tab"
            aria-selected={index === selected}
            aria-controls={index === selected ? panelId : undefined}
            tabIndex={index === selected ? 0 : -1}
            disabled={tab.disabled}
            className="studio-tab"
            data-hint={tab.label}
            data-hint-disabled={tab.disabledReason}
            onClick={() => onChange(tab.id)}
          >
            <span className="studio-tab-label">{tab.label}</span>
            {tab.badge ? <span className="studio-tab-badge">{tab.badge}</span> : null}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={panelId} aria-labelledby={tabId(tabs[selected]?.id ?? "")} className="studio-tabpanel" tabIndex={0}>
        {tabs.length > 0 ? children(tabs[selected]!.id) : null}
      </div>
    </div>
  );
}
