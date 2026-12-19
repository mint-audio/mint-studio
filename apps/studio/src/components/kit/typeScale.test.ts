import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

/** The type scale of DESIGN.md (Typography): six steps plus the Booth readout, and two weights. */
const SIZE = /^var\(--studio-text-(xs|sm|md|lg|xl|deck|readout)\)$/;
const WEIGHTS = new Set(["400", "600"]);

/** Every font size or weight in `css` that is not on the scale, as "line: declaration". */
function offScale(css: string): string[] {
  const found: string[] = [];
  css.split("\n").forEach((line, at) => {
    for (const [, property = "", raw = ""] of line.matchAll(/(?:^|[;{\s])(font|font-size|font-weight)\s*:\s*([^;}]+)/g)) {
      const value = raw.trim().replace(/\s*!important$/, "");
      if (value === "inherit") continue;
      const bad = property === "font-size" ? !SIZE.test(value)
        : property === "font-weight" ? !WEIGHTS.has(value)
        : (() => {
          const [weight, size = ""] = value.split(/\s+/);
          return weight === undefined || !WEIGHTS.has(weight) || !SIZE.test(size.split("/")[0] ?? "");
        })();
      if (bad) found.push(`${at + 1}: ${property}: ${value}`);
    }
  });
  return found;
}

const PANELS = ["deck", "mixer", "waveforms", "effects", "stems", "library", "history", "export", "setup", "settings", "plugins", "theme", "padgrid", "editor", "set"];
const ROOTS = [
  join(__dirname, "../../../../../packages/ui/src"),
  ...["components", "shell", "workspace", "dev", ...PANELS.map((panel) => `panels/${panel}`)].map((area) => join(__dirname, "../..", area)),
];

describe("type scale", () => {
  it("accepts the tokens and the two weights, and rejects anything else", () => {
    expect(offScale(".a { font: 600 var(--studio-text-sm)/var(--studio-text-sm-line) var(--studio-font); font-size: var(--studio-text-xs); font-weight: 400; font: inherit; }")).toEqual([]);
    expect(offScale(".a { font-size: 11px; }\n.b { font: 700 var(--studio-text-sm)/1 var(--studio-font); }\n.c { font: 600 0.625rem/1 x; font-weight: 800; }")).toEqual([
      "1: font-size: 11px",
      "2: font: 700 var(--studio-text-sm)/1 var(--studio-font)",
      "3: font: 600 0.625rem/1 x",
      "3: font-weight: 800",
    ]);
  });

  it.each(ROOTS.flatMap((root) => readdirSync(root).filter((name) => name.endsWith(".css")).map((name) => join(root, name))))("%s stays on the scale", (path) => {
    expect(offScale(readFileSync(path, "utf8"))).toEqual([]);
  });
});
