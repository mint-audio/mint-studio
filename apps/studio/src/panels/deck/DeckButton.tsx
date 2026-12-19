import type { ButtonHTMLAttributes, MouseEvent, ReactNode, Ref } from "react";

export interface DeckButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "aria-label" | "disabled"> {
  /** The accessible name, also what the hint bar says. */
  readonly label: string;
  /** The registry command it runs, so the hint bar adds its key. */
  readonly command?: string;
  /** The command's params as this control runs it (deck, index…): the hint bar names a key only when its fixed params match these. */
  readonly params?: Readonly<Record<string, unknown>>;
  readonly pressed?: boolean;
  /** Why it cannot be used now; the button stays focusable and hoverable so the hint bar can say this. */
  readonly reason?: string | null;
  readonly children: ReactNode;
  readonly ref?: Ref<HTMLButtonElement>;
}

/** A deck control: a real button with a name, its pressed state, and a reason in place of a silent `disabled`. */
export function DeckButton({ label, command, params, pressed, reason, className, onClick, children, ref, ...rest }: DeckButtonProps) {
  const off = Boolean(reason);
  return (
    <button
      type="button"
      ref={ref}
      {...rest}
      className={`studio-button deck-button${className ? ` ${className}` : ""}`}
      aria-label={label}
      aria-pressed={pressed}
      aria-disabled={off || undefined}
      aria-description={reason ?? undefined}
      data-hint={label}
      data-hint-disabled={reason ?? undefined}
      data-command={command}
      data-command-params={command && params ? JSON.stringify(params) : undefined}
      onClick={(event: MouseEvent<HTMLButtonElement>) => {
        if (!off) onClick?.(event);
      }}
    >
      {children}
    </button>
  );
}
