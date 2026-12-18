import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { describe, expect, it } from "vitest";
import { trimThemes } from "./dockviewThemes";

describe("dockview theme trimming", () => {
  it("keeps structural rules and abyss, drops other themes from lists and at-rules", () => {
    const css = [
      "/* a { b } */ .dv-tab { color: red; }",
      ".dockview-theme-nord .dv-tab, .dockview-theme-abyss .dv-tab { color: blue; }",
      ".dockview-theme-dracula { --x: 1; }",
      "@media (pointer: coarse) { .dockview-theme-nord .dv-sash { width: 4px; } .dv-sash { width: 2px; } }",
      "@media (hover: none) { .dockview-theme-light .dv-tab { opacity: 1; } }",
    ].join("\n");
    const out = trimThemes(css);
    expect(out).toContain(".dv-tab{ color: red; }");
    expect(out).toContain(".dockview-theme-abyss .dv-tab{ color: blue; }");
    expect(out).not.toMatch(/nord|dracula|light/);
    expect(out).toContain("@media (pointer: coarse){");
    expect(out).toContain(".dv-sash{ width: 2px; }");
    expect(out).not.toContain("hover: none");
  });

  it("leaves dockview's own stylesheet balanced and a fraction of its size", () => {
    const path = createRequire(import.meta.url).resolve("dockview-react/dist/styles/dockview.css");
    const css = readFileSync(path, "utf8");
    const out = trimThemes(css);
    expect(out.split("{").length).toBe(out.split("}").length);
    expect(out).toContain(".dockview-theme-abyss{");
    expect(out).toContain(".dv-groupview");
    expect(out.match(/\.dockview-theme-(?!abyss[^-])[\w-]+/g)).toBeNull();
    expect(out.length).toBeLessThan(css.length / 2);
  });
});
