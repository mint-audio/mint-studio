import { CSS_MAX } from "./tokens";

const FORBIDDEN = /url\s*\(|@|expression\s*\(|image-set\s*\(|\\|<|javascript:/i;
const SELECTOR = /^(:root|\.studio-[a-z0-9_-]+(?:[ >+~]+\.studio-[a-z0-9_-]+)*(?::[a-z-]+(?:\([^)]*\))?)*)$/;

/**
 * Keeps theme CSS to what DESIGN.md allows: flat rules whose selectors are `:root` or `.studio-*` classes,
 * and no way to fetch anything (`url()`, `@import`, `image-set()`). Returns null when the CSS is not allowed.
 */
export function sanitizeThemeCss(css: string): string | null {
  if (css.length > CSS_MAX || FORBIDDEN.test(css)) return null;
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
  let rest = stripped.trim();
  while (rest.length > 0) {
    const open = rest.indexOf("{");
    const close = rest.indexOf("}");
    if (open < 0 || close < open || rest.slice(open + 1, close).includes("{")) return null;
    const selectors = rest.slice(0, open).split(",").map((one) => one.trim());
    if (selectors.some((one) => !SELECTOR.test(one))) return null;
    rest = rest.slice(close + 1).trim();
  }
  return stripped.trim();
}
