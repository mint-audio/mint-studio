/**
 * A bridge's error code, kept out of the sentence the DJ reads: a "Details" disclosure holding the code, for a bug report or support.
 * Nothing when there is no code.
 */
export function ErrorCode({ code }: { readonly code: string | null | undefined }) {
  if (!code) return null;
  return (
    <details className="error-code">
      <summary>Details</summary>
      <span className="error-code-line">Error code <code className="settings-code">{code}</code></span>
    </details>
  );
}
