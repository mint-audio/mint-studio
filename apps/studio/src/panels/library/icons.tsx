import type { CrateKind } from "../../bridge/library";

const PATHS: Readonly<Record<CrateKind, string>> = {
  folder: "M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z",
  crate: "M4 8h16v11H4zM4 8l2-3h12l2 3M9 12h6",
  smart: "M4 8h16v11H4zM4 8l2-3h12l2 3M12 11v5M9.5 13.5h5",
};

/** Folder, crate and smart crate each have their own shape (DESIGN.md, Library: distinct icons); the smart one carries a rule mark. */
export function CrateIcon({ kind }: { kind: CrateKind }) {
  return (
    <svg className="icon lib-crate-icon" data-kind={kind} width={15} height={15} viewBox="0 0 24 24" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" style={{ strokeWidth: "var(--studio-icon-weight)" }}>
      <path d={PATHS[kind]} />
      {kind === "smart" ? <path d="M17 2.5l.9 1.8 1.8.9-1.8.9-.9 1.8-.9-1.8-1.8-.9 1.8-.9z" /> : null}
    </svg>
  );
}

/** History: a clock face. */
export function ClockIcon() {
  return (
    <svg className="icon" width={15} height={15} viewBox="0 0 24 24" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" style={{ strokeWidth: "var(--studio-icon-weight)" }}>
      <path d="M12 12m-8.5 0a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0-17 0M12 7.5V12l3 2" />
    </svg>
  );
}

/** Stems ready: four upright bars of different heights (four stems), so it never reads as a drag handle. */
export function StemsIcon({ size = 15 }: { size?: number }) {
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" strokeLinecap="round" style={{ strokeWidth: "calc(var(--studio-icon-weight) * 1.4)" }}>
      <path d="M5 9v6M9.67 5v14M14.33 8v8M19 10.5v3" />
    </svg>
  );
}
