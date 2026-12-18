import type { Plugin } from "vite";

/** Dockview's one stylesheet carries every bundled theme; the dock draws only `abyss` (its default), restyled by `.studio-dock`. */
const KEEP = "dockview-theme-abyss";
const THEME = /\.dockview-theme-[\w-]+/g;

const keepSelector = (selector: string): boolean => [...selector.matchAll(THEME)].every(([name]) => name === `.${KEEP}`);

/** Drops the selectors (and rules left with none) that name another theme, at any depth of at-rule blocks. */
export function trimThemes(css: string): string {
  const source = css.replace(/\/\*[\s\S]*?\*\//g, "");
  let out = "";
  let at = 0;
  while (at < source.length) {
    const open = source.indexOf("{", at);
    if (open < 0) {
      out += source.slice(at);
      break;
    }
    let depth = 1;
    let close = open + 1;
    for (; close < source.length && depth > 0; close += 1) {
      if (source[close] === "{") depth += 1;
      else if (source[close] === "}") depth -= 1;
    }
    const prelude = source.slice(at, open).trim();
    const body = source.slice(open + 1, close - 1);
    if (prelude.startsWith("@")) {
      const inner = /^@(media|supports|layer|container)\b/.test(prelude) ? trimThemes(body) : body;
      if (inner.trim()) out += `${prelude}{${inner}}\n`;
    } else {
      const kept = prelude.split(",").map((one) => one.trim()).filter(keepSelector);
      if (kept.length > 0) out += `${kept.join(",")}{${body}}\n`;
    }
    at = close;
  }
  return out;
}

/** Vite plugin: ships dockview's structural rules and the one theme in use, not the other seventeen. */
export function dockviewThemes(): Plugin {
  return {
    name: "mint-studio:dockview-themes",
    enforce: "pre",
    transform(code, id) {
      return /dockview(-react)?\/dist\/styles\/dockview\.css$/.test(id.split("?")[0]!) ? { code: trimThemes(code), map: null } : null;
    },
  };
}
