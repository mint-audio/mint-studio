import type { ReactNode } from "react";

export type PanelState = "pending" | "empty" | "unavailable" | "failed";

export interface StateBlockProps {
  readonly kind: PanelState;
  readonly title: string;
  /** Pending: what is happening. Empty: the next action. Unavailable: why and how to enable. Failed: the short cause. */
  readonly detail?: string | undefined;
  /** Percent 0–100 for a determinate pending state; omit for a skeleton. */
  readonly progress?: number | undefined;
  readonly children?: ReactNode;
}

/** The one glyph per state, for any view that draws a state inline (a waveform lane, a rack row) instead of as a block. */
export const STATE_ICONS: Readonly<Record<PanelState, string>> = { pending: "…", empty: "∅", unavailable: "⊘", failed: "⚠" };

/** The four states are distinct in shape, icon, wording and role (DESIGN.md, States). */
export function StateBlock({ kind, title, detail, progress, children }: StateBlockProps) {
  const progressText = progress === undefined ? undefined : `${Math.round(progress)}%`;
  return (
    <div className={`studio-state studio-state-${kind}`} role={kind === "failed" ? "alert" : "status"} data-state={kind}>
      <span className="studio-state-icon" aria-hidden="true">{STATE_ICONS[kind]}</span>
      <div className="studio-state-body">
        <p className="studio-state-title">{title}{progressText ? ` ${progressText}` : ""}</p>
        {detail ? <p className="studio-state-detail">{detail}</p> : null}
        {kind === "pending" ? (
          progress === undefined ? <span className="studio-skeleton studio-skeleton-line" aria-hidden="true" /> : (
            <div className="studio-progress" role="progressbar" aria-label={title} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(progress)}>
              <div className="studio-progress-bar" style={{ width: `${Math.max(0, Math.min(100, progress))}%` }} />
            </div>
          )
        ) : null}
        {children ? <div className="studio-state-actions">{children}</div> : null}
      </div>
    </div>
  );
}

export function Skeleton({ lines = 3, label }: { readonly lines?: number; readonly label: string }) {
  return (
    <div className="studio-skeleton-group" role="status" aria-label={label} data-state="pending">
      {Array.from({ length: lines }, (_, at) => <span key={at} className="studio-skeleton studio-skeleton-line" aria-hidden="true" />)}
    </div>
  );
}
