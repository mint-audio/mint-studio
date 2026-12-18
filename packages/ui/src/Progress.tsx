import "./progress.css";

export interface ProgressProps {
  /** What is progressing ("Splitting stems"): the accessible name. */
  readonly label: string;
  /** 0–1, or null while the amount is unknown (indeterminate). */
  readonly value: number | null;
  /** Spoken and shown instead of the percentage ("12.4 of 80 MB"). */
  readonly valueText?: string;
  /** `danger` for a failing job, `muted` for a paused or cancelled one. */
  readonly tone?: "accent" | "danger" | "muted";
}

const percent = (value: number) => Math.round(Math.max(0, Math.min(1, value)) * 100);

function aria(label: string, value: number | null, valueText: string | undefined) {
  return {
    role: "progressbar" as const,
    "aria-label": label,
    "aria-valuemin": 0,
    "aria-valuemax": 100,
    "aria-valuenow": value === null ? undefined : percent(value),
    "aria-valuetext": valueText ?? (value === null ? "In progress" : `${percent(value)}%`),
  };
}

export interface ProgressBarProps extends ProgressProps {
  /** Print the label and the value above the bar. */
  readonly showLabel?: boolean;
  readonly size?: "thin" | "regular";
}

/** A determinate or indeterminate bar (DESIGN.md, States: pending is "a determinate bar with a label"). */
export function ProgressBar({ label, value, valueText, tone = "accent", showLabel = false, size = "regular" }: ProgressBarProps) {
  return (
    <div className="studio-progressbar" data-tone={tone} data-size={size}>
      {showLabel ? (
        <div className="studio-progressbar-caption" aria-hidden="true">
          <span className="studio-progressbar-label">{label}</span>
          <span className="studio-progressbar-value">{valueText ?? (value === null ? "" : `${percent(value)}%`)}</span>
        </div>
      ) : null}
      <div className="studio-progressbar-track" {...aria(label, value, valueText)} data-indeterminate={value === null || undefined}>
        <div className="studio-progressbar-fill" style={value === null ? undefined : { width: `${percent(value)}%` }} />
      </div>
    </div>
  );
}

export interface ProgressRingProps extends ProgressProps {
  /** Edge length in CSS px. */
  readonly size?: number;
  /** Print the percentage in the middle (from 32 px up). */
  readonly showValue?: boolean;
}

/** A circular progress mark for tight spots: a pad, a row badge, a job chip. */
export function ProgressRing({ label, value, valueText, tone = "accent", size = 24, showValue = false }: ProgressRingProps) {
  const shown = value === null ? 25 : percent(value);
  return (
    <span className="studio-progressring" data-tone={tone} data-indeterminate={value === null || undefined} style={{ width: size, height: size }} {...aria(label, value, valueText)}>
      <svg viewBox="0 0 36 36" aria-hidden="true" focusable="false">
        <circle className="studio-progressring-track" cx="18" cy="18" r="15.5" pathLength="100" />
        <circle className="studio-progressring-fill" cx="18" cy="18" r="15.5" pathLength="100" strokeDasharray={`${shown} 100`} />
      </svg>
      {showValue && value !== null && size >= 32 ? <span className="studio-progressring-value" aria-hidden="true">{shown}</span> : null}
    </span>
  );
}
