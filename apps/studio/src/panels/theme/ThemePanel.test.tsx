import { BUILTIN_THEMES, MINT_THEME } from "@mint-studio/theme";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { contrastIssues, issueSummary } from "./themeChecks";
import { ThemePanel } from "./ThemePanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function setup() {
  const services = testServices();
  disposers.push(services.dispose);
  render(<ServicesProvider services={services}><ThemePanel /></ServicesProvider>);
  return services;
}

const hifi = BUILTIN_THEMES.find((theme) => theme.name === "Hi-Fi")!;
/** A light theme whose accent reads as text but is too faint for Booth's 7:1 (every built-in theme passes it). */
const light = { ...hifi, name: "Paper", colors: { ...hifi.colors, accent: "#9a3b12", danger: "#a1260f" }, stems: { ...hifi.stems, voice: "#9a3b12" } };
const file = (text: string, name = "theme.json") => new File([text], name, { type: "application/json" });

describe("theme checks", () => {
  it("passes Mint and lists the Booth pairs a lighter theme misses", () => {
    expect(contrastIssues(MINT_THEME)).toEqual([]);
    expect(issueSummary([])).toBe("Readable everywhere");
    expect(BUILTIN_THEMES.flatMap((theme) => contrastIssues(theme))).toEqual([]);
    const issues = contrastIssues(light);
    expect(issues.every((issue) => issue.rule === "booth" && issue.needed === 7)).toBe(true);
    expect(issues.map((issue) => `${issue.foreground} on ${issue.background}`)).toContain("accent on surface");
  });

  it("flags hard-to-read text and a stem colour the theme sets too faint", () => {
    const faint = { ...MINT_THEME, name: "Faint", colors: { ...MINT_THEME.colors, muted: "#3a4040" }, stems: { bass: "#1c2024" } };
    const issues = contrastIssues(faint);
    expect(issues.filter((issue) => issue.rule === "text").map((issue) => issue.foreground)).toContain("muted text");
    expect(issues.find((issue) => issue.rule === "stem")?.foreground).toBe("bass stem");
    expect(issueSummary(issues)).toMatch(/hard to read/);
  });
});

describe("theme panel", () => {
  it("lists the themes as radios with the active one checked, and switches the app when one is chosen", async () => {
    const services = setup();
    const group = screen.getByRole("group", { name: "Themes" });
    const radios = within(group).getAllByRole("radio");
    expect(radios).toHaveLength(BUILTIN_THEMES.length);
    expect(within(group).getByRole("radio", { name: /^Mint/ })).toBeChecked();
    fireEvent.click(within(group).getByRole("radio", { name: /^Minimal/ }));
    await waitFor(() => expect(services.theme.state.get().active).toBe("Minimal"));
    expect(document.documentElement.style.getPropertyValue("--studio-accent")).toBe(MINIMAL_ACCENT);
  });

  it("previews a focused theme without applying it, with its contrast report", () => {
    const services = setup();
    act(() => screen.getByRole("radio", { name: /^Hi-Fi/ }).focus());
    expect(screen.getByRole("heading", { name: /Preview · Hi-Fi\s*\(not applied/ })).toBeInTheDocument();
    const preview = screen.getByRole("img", { name: /^Preview of Hi-Fi/ });
    expect(preview.style.getPropertyValue("--studio-accent")).toBe(hifi.colors.accent);
    expect(services.theme.state.get().active).toBe("Mint");
    expect(screen.getByText(/Every required pair reads at 4\.5:1/)).toBeInTheDocument();
  });

  it("reports the Booth pairs an imported theme misses in its preview", async () => {
    setup();
    fireEvent.change(screen.getByLabelText("Theme file"), { target: { files: [file(JSON.stringify(light))] } });
    expect(await screen.findByRole("radio", { name: /^Paper/ })).toBeChecked();
    expect(screen.getByRole("status")).toHaveTextContent(/accent on surface.*needs 7:1/);
  });

  it("imports a theme file, uses it, and removes it again", async () => {
    const services = setup();
    const theme = { name: "Night Owl", colors: { ...MINT_THEME.colors, accent: "#7aa2ff" } };
    fireEvent.change(screen.getByLabelText("Theme file"), { target: { files: [file(JSON.stringify(theme))] } });
    expect(await screen.findByRole("radio", { name: /^Night Owl/ })).toBeChecked();
    expect(services.theme.state.get().active).toBe("Night Owl");
    fireEvent.click(screen.getByRole("button", { name: "Remove Night Owl" }));
    await waitFor(() => expect(screen.queryByRole("radio", { name: /^Night Owl/ })).not.toBeInTheDocument());
    expect(services.theme.state.get().active).toBe("Mint");
  });

  it("refuses a file that is not a theme and says why, keeping the current theme", async () => {
    const services = setup();
    fireEvent.change(screen.getByLabelText("Theme file"), { target: { files: [file("[1, 2]", "list.json")] } });
    expect(await screen.findByRole("alert")).toHaveTextContent(/^⚠ Not imported\. list\.json: /);
    expect(services.theme.state.get().active).toBe("Mint");
  });
});

const MINIMAL_ACCENT = BUILTIN_THEMES.find((theme) => theme.name === "Minimal")!.colors.accent;
