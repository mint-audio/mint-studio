import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { HintProvider, ShellHints } from "../../shell/hints";
import { testServices } from "../../testServices";
import { ExportPanel } from "./ExportPanel";
import { exportForm } from "./exportForm";
import { exportFolder, formatBytes } from "./labels";
import { openExport } from "./openExport";
import { warningText } from "./Reports";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function setup() {
  const services = testServices();
  services.commands.start();
  disposers.push(services.dispose);
  const tracks = [];
  for (const [id, title] of [["a", "Night Drive"], ["b", "Morning Light"], ["c", "Low Tide"]] as const) {
    tracks.push(await services.library.tracksEnsure({ plugin_id: "org.mint.source.local-files", track: { id, title, artist: "Fictional Artist" }, file: { path: `/music/${id}.mp3`, size_bytes: 8_000_000 } }));
  }
  const user = userEvent.setup();
  const hints = new ShellHints();
  render(<ServicesProvider services={services}><HintProvider value={hints}><ExportPanel /></HintProvider></ServicesProvider>);
  return { services, user, hints, tracks: tracks.map((track) => track.uid) };
}

describe("Export sheet: Prepare for rekordbox", () => {
  it("asks for a target first, then exports and shows the report with Open folder", async () => {
    const { services, user } = await setup();
    expect(screen.getByText("Choose where to export")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    expect(await screen.findByText("/mock/folder")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Prepare for rekordbox" }));
    const report = await screen.findByRole("region", { name: "Export report" });
    expect(within(report).getByText("Ready for rekordbox")).toBeInTheDocument();
    expect(within(report).getByLabelText("Totals")).toHaveTextContent(/Copied\d/);
    await user.click(within(report).getByRole("button", { name: "Open folder" }));
    expect(services.mock.system.revealed).toEqual(["/mock/folder/MintStudio"]);
  });

  it("says in the hint bar how the export ended and brings the report into view", async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    const { user, hints } = await setup();
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    await user.click(screen.getByRole("button", { name: "Prepare for rekordbox" }));
    const report = await screen.findByRole("region", { name: "Export report" });
    expect(hints.spoken.get()?.text).toMatch(/^Prepare for rekordbox finished: 3 copied, \d+ warnings?$/);
    expect(scrolled).toHaveBeenCalledTimes(1);
    expect(scrolled.mock.contexts[0]).toContainElement(report);
  });

  it("is empty until a crate is ticked when exporting crates", async () => {
    const { services, user } = await setup();
    await services.library.cratesCreate({ parent: null, kind: "crate", name: "Peak time" });
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    await user.click(screen.getByRole("radio", { name: /Crates and folders/ }));
    expect(screen.getByText("Nothing selected")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Prepare for rekordbox" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("checkbox", { name: /Peak time/ }));
    expect(screen.getByRole("button", { name: "Prepare for rekordbox" })).toBeEnabled();
  });

  it("counts crate entries that repeat a track, before the export and beside its totals", async () => {
    const { services, user, tracks } = await setup();
    const [a, b, c] = tracks as [string, string, string];
    for (const [name, members] of [["Peak time", [a, b]], ["Closing", [b, c]]] as const) {
      const crate = await services.library.cratesCreate({ parent: null, kind: "crate", name });
      await services.library.cratesAdd({ crate: crate.uid, tracks: [...members] });
    }
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    await user.click(screen.getByRole("radio", { name: /Crates and folders/ }));
    await user.click(await screen.findByRole("checkbox", { name: /Peak time/ }));
    await user.click(screen.getByRole("checkbox", { name: /Closing/ }));
    expect(await screen.findByText(/from 4 crate entries: 1 repeats a track already in another chosen crate, copied once/)).toHaveTextContent(/^3 tracks/);
    await user.click(screen.getByRole("button", { name: "Prepare for rekordbox" }));
    const report = await screen.findByRole("region", { name: "Export report" });
    expect(within(report).getByLabelText("Totals")).toHaveTextContent(/Copied3/);
    expect(within(report).getByText(/4 crate entries hold 3 different tracks: 1 entry repeats a track/)).toBeInTheDocument();
  });

  it("turns Render edits on when the scope has saved edits, until the DJ chooses, and skips unplayable formats by default", async () => {
    const { services, user, tracks } = await setup();
    const render = screen.getByRole("checkbox", { name: /Render edits/ });
    expect(await screen.findByText((_, element) => element?.tagName === "P" && element.textContent === "3 tracks.")).toHaveAttribute("role", "status");
    expect(render).not.toBeChecked();
    const at = new Date(0).toISOString();
    await services.library.editsPut({ uid: "01JH00000000000000000EDIT1", track: tracks[0]!, name: "Short", position: 0, beats_per_bar: 4, regions: [{ source_beat: 0, beats: 16 }], created_at: at, updated_at: at });
    expect(await screen.findByText(/1 track has saved edits/)).toBeInTheDocument();
    expect(render).toBeChecked();
    expect(render).toHaveAccessibleName(/On because 1 track here has saved edits/);
    await user.click(render);
    expect(render).not.toBeChecked();
    expect(exportForm(services).get().club.renderEdits).toBe(false);
    expect(screen.getByRole("checkbox", { name: /Skip formats CDJs cannot play/ })).toBeChecked();
    await user.click(screen.getByRole("radio", { name: "Any player" }));
    expect(screen.getByRole("checkbox", { name: /Skip formats CDJs cannot play/ })).not.toBeChecked();
  });

  it("shows a refused target on the target line, by its library code", async () => {
    const { services, user } = await setup();
    vi.spyOn(services.mock.system, "pickFolder").mockResolvedValue("not/a/drive");
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    await user.click(await screen.findByRole("button", { name: "Prepare for rekordbox" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Library: target_invalid");
    expect(alert).toHaveTextContent("Choose a folder or drive that exists");
  });
});

describe("Export sheet: rekordbox XML", () => {
  it("imports a collection and reports what was added, updated and lost", async () => {
    const { user } = await setup();
    await user.click(screen.getByRole("tab", { name: "rekordbox XML" }));
    expect(screen.getByRole("button", { name: "Import collection" })).toBeDisabled();
    await user.click(screen.getAllByRole("button", { name: "Choose…" })[0]!);
    expect(screen.getByLabelText("Collection XML to import")).toHaveTextContent("/mock/files/chosen.xml");
    await user.selectOptions(screen.getByRole("combobox", { name: "Beat grids" }), "keep_analysis");
    await user.click(screen.getByRole("button", { name: "Add a folder mapping" }));
    await user.type(screen.getByRole("textbox", { name: "Folder in the XML, row 1" }), "D:\\Music");
    await user.type(screen.getByRole("textbox", { name: "Folder here, row 1" }), "/music");
    await user.click(screen.getByRole("button", { name: "Import collection" }));
    const report = await screen.findByRole("region", { name: "Import report" });
    expect(within(report).getByLabelText("Counts")).toHaveTextContent(/Added8/);
    expect(within(report).getByText("Fade marks")).toBeInTheDocument();
    expect(within(report).getByText("File not found")).toBeInTheDocument();
  });

  it("opens the missing files from their tile and relinks them by mapping the moved folder", async () => {
    const { services, user } = await setup();
    await user.click(screen.getByRole("tab", { name: "rekordbox XML" }));
    await user.click(screen.getAllByRole("button", { name: "Choose…" })[0]!);
    await user.click(screen.getByRole("button", { name: "Import collection" }));
    const report = await screen.findByRole("region", { name: "Import report" });
    expect(within(report).getByText("File not found").closest("summary")).toHaveTextContent(/8$/);
    const tile = within(report).getByRole("button", { name: /^Files missing: 8/ });
    expect(tile).toHaveAttribute("aria-expanded", "false");
    await user.click(tile);
    expect(tile).toHaveAttribute("aria-expanded", "true");
    const relink = await within(report).findByRole("region", { name: "Relink missing files" });
    expect(await within(relink).findByRole("textbox", { name: "Old folder" })).toHaveValue("D:/Old Laptop/Music");
    expect(within(relink).getByRole("list", { name: "Missing tracks" }).children).toHaveLength(8);
    vi.spyOn(services.mock.system, "pickFolder").mockResolvedValue("/Users/dj/Music");
    const relocate = vi.spyOn(services.library, "tracksRelocate");
    await user.click(within(relink).getByRole("button", { name: "Choose…" }));
    await user.click(within(relink).getByRole("button", { name: "Relink 8 files" }));
    expect(await within(relink).findByRole("button", { name: "All relinked" })).toBeDisabled();
    expect(within(relink).getByRole("status")).toHaveTextContent("8 relinked");
    expect(relocate).toHaveBeenCalledWith(expect.objectContaining({ track_id: "/Users/dj/Music/Promo 1.mp3" }));
    // The tile counts down, its name reads cleanly, and each row shows where its file is now.
    expect(within(report).getByRole("button", { name: "Files missing: 0. Hide" })).toBeInTheDocument();
    const row = within(within(relink).getByRole("list", { name: "Missing tracks" })).getAllByRole("listitem")[0]!;
    expect(row).toHaveTextContent("/Users/dj/Music/Promo 1.mp3");
    expect(row).not.toHaveTextContent("D:/Old Laptop/Music/Promo 1.mp3");
  });

  it("exports XML to a chosen file and offers to show it", async () => {
    const { services, user } = await setup();
    await user.click(screen.getByRole("tab", { name: "rekordbox XML" }));
    await user.click(screen.getAllByRole("button", { name: "Choose…" })[1]!);
    await user.click(screen.getByRole("button", { name: "Export XML" }));
    const report = await screen.findByRole("region", { name: "Export report" });
    expect(within(report).getByLabelText("Counts")).toHaveTextContent(/Tracks3/);
    await user.click(within(report).getByRole("button", { name: "Show file" }));
    expect(services.mock.system.revealed).toEqual(["/mock/save/mint-studio-collection.xml"]);
  });
});

describe("Export sheet: recordings and tabs", () => {
  it("records the mix and lists the recording with Reveal", async () => {
    const { services, user } = await setup();
    services.studio.start();
    await user.click(screen.getByRole("tab", { name: "Recordings" }));
    expect(await screen.findByText("No recordings yet")).toBeInTheDocument();
    await user.click(await screen.findByRole("button", { name: "Start recording" }));
    expect(await screen.findByText("Recording")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Stop recording" }));
    const list = await screen.findByRole("list", { name: "Recent recordings" });
    const reveal = within(list).getByRole("button", { name: /^Reveal / });
    await user.click(reveal);
    expect(services.mock.system.revealed).toHaveLength(1);
    expect(await services.documents.read("settings", "recordings")).toContain(services.mock.system.revealed[0]);
  });

  it("moves between tabs with the arrow keys", async () => {
    const { user } = await setup();
    screen.getByRole("tab", { name: "Prepare for rekordbox" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "rekordbox XML" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "rekordbox XML" })).toHaveFocus();
    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: "Recordings" })).toHaveAttribute("aria-selected", "true");
  });
});

describe("opening the sheet from a command", () => {
  it("opens the club tab with the selected tracks as the scope", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    services.commands.start();
    const run = vi.spyOn(services.commands, "run");
    services.view.update((state) => ({ ...state, selection: { ...state.selection, tracks: ["t1", "t2"] } }));
    exportForm(services).update((state) => ({ ...state, tab: "recordings" }));
    await openExport(services, "club");
    expect(run).toHaveBeenCalledWith("view.panel.open", { panel: "export" });
    expect(exportForm(services).get()).toMatchObject({ tab: "club", club: { scope: "tracks" } });
  });

  it("takes the open crate when no track is selected, for both club and rekordbox", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    services.commands.start();
    services.view.update((state) => ({ ...state, selection: { ...state.selection, crate: "crate-1" } }));
    await openExport(services, "rekordbox");
    expect(exportForm(services).get()).toMatchObject({ tab: "rekordbox", club: { scope: "nodes", nodes: ["crate-1"] }, rbExport: { scope: "nodes", nodes: ["crate-1"] } });
  });
});

describe("export labels", () => {
  it("does not repeat a warning's label when the library's message already says it", () => {
    expect(warningText("Tags are not part of rekordbox XML", "Tags are not part of rekordbox XML; they stay in Mint Studio.")).toEqual({
      title: null, message: "Tags are not part of rekordbox XML; they stay in Mint Studio.",
    });
    expect(warningText("FAT32 drive: files over 4 GB are skipped", "The stick is FAT32.")).toEqual({ title: "FAT32 drive: files over 4 GB are skipped", message: "The stick is FAT32." });
  });

  it("formats sizes and the export folder for each path style", () => {
    expect(formatBytes(1_536_000_000)).toBe("1.5 GB");
    expect(exportFolder("E:\\")).toBe("E:\\MintStudio");
    expect(exportFolder("/Volumes/STICK/")).toBe("/Volumes/STICK/MintStudio");
  });
});
