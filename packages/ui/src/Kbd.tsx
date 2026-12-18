import "./kbd.css";

/** Splits "Ctrl+Shift+K" into keys; a trailing "+" is the plus key itself ("Ctrl++"). */
export function splitKeys(keys: string): string[] {
  const parts: string[] = [];
  let rest = keys.trim();
  while (rest.length > 0) {
    const at = rest.indexOf("+", 1);
    if (at < 0) {
      parts.push(rest);
      break;
    }
    parts.push(rest.slice(0, at));
    rest = rest.slice(at + 1);
  }
  return parts;
}

export interface KbdProps {
  /** One shortcut as the keymap prints it ("Ctrl+K", "Shift+F10", "⌘K" on macOS). */
  readonly keys: string;
  readonly className?: string | undefined;
}

/** A keyboard shortcut drawn as key caps. Screen readers hear the shortcut once, as written, not each cap. */
export function Kbd({ keys, className }: KbdProps) {
  const parts = splitKeys(keys);
  return (
    <kbd className={`studio-kbd${className ? ` ${className}` : ""}`} aria-label={keys}>
      {parts.map((part, at) => (
        <span key={`${part}-${at}`} className="studio-kbd-key" aria-hidden="true">{part}</span>
      ))}
    </kbd>
  );
}
