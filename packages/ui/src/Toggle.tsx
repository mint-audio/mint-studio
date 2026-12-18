import type { ReactNode, Ref } from "react";
import "./toggle.css";

export interface ToggleProps {
  /** Accessible name and, for the switch, the visible label. */
  readonly label: string;
  readonly checked: boolean;
  readonly onChange: (checked: boolean) => void;
  /**
   * `switch` (default): a track and thumb with "On"/"Off" beside it, for settings. `button`: a latching button (`aria-pressed`) for
   * performance toggles (keylock, quantize, slip) whose content is `children` or the label.
   */
  readonly variant?: "switch" | "button";
  readonly children?: ReactNode;
  readonly hint?: string;
  /** The registry command it runs: the hint bar prints its key. */
  readonly command?: string;
  readonly disabled?: boolean;
  readonly disabledReason?: string;
  /** Booth: at least 44 px (DESIGN.md, Booth rules). */
  readonly size?: "studio" | "booth";
  readonly className?: string;
  readonly ref?: Ref<HTMLButtonElement>;
}

/** An on/off control. The state is spoken (`aria-checked` or `aria-pressed`) and shown as words or a lit edge, never by colour alone. */
export function Toggle({ label, checked, onChange, variant = "switch", children, hint, command, disabled = false, disabledReason, size = "studio", className, ref }: ToggleProps) {
  const common = {
    ref,
    type: "button" as const,
    disabled,
    "data-hint": hint ?? label,
    "data-hint-disabled": disabledReason,
    "data-command": command,
    "data-size": size,
    onClick: () => onChange(!checked),
  };
  if (variant === "button") {
    return (
      <button {...common} aria-pressed={checked} aria-label={children ? label : undefined} className={`studio-button studio-toggle-button${className ? ` ${className}` : ""}`}>
        {children ?? label}
      </button>
    );
  }
  return (
    <button {...common} role="switch" aria-checked={checked} className={`studio-switch${className ? ` ${className}` : ""}`}>
      <span className="studio-switch-label">{label}</span>
      <span className="studio-switch-track" aria-hidden="true"><span className="studio-switch-thumb" /></span>
      <span className="studio-switch-state" aria-hidden="true">{checked ? "On" : "Off"}</span>
    </button>
  );
}
