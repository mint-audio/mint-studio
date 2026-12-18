import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { ExportPanel } from "./ExportPanel";
import { exportFolder, formatBytes } from "./labels";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function setup() {
  const services = testServices();
  services.commands.start();
  disposers.push(services.dispose);
  for (const [id, title] of [["a", "Night Drive"], ["b", "Morning Light"], ["c", "Low Tide"]] as const) {
    await services.library.tracksEnsure({ plugin_id: "org.mint.source.local-files", track: { id, title, artist: "Fictional Artist" }, file: { path: `/music/${id}.mp3`, size_bytes: 8_000_000 } });
  }
  const user = userEvent.setup();
  render(<ServicesProvider services={services}><ExportPanel /></ServicesProvider>);
  return { services, user };
}

describe("Export sheet: Export for club", () => {
  it("asks for a target first, then exports and shows the report with Open folder", async () => {
    const { services, user } = await setup();
    expect(screen.getByText("Choose where to export")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    expect(await screen.findByText("/mock/folder")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Export for club" }));
    const report = await screen.findByRole("region", { name: "Export report" });
    expect(within(report).getByText("Export finished")).toBeInTheDocument();
    expect(within(report).getByLabelText("Totals")).toHaveTextContent(/Copied\d/);
    await user.click(within(report).getByRole("button", { name: "Open folder" }));
    expect(services.mock.system.revealed).toEqual(["/mock/folder/MintStudio"]);
  });

  it("is empty until a crate is ticked when exporting crates", async () => {
    const { services, user } = await setup();
    await services.library.cratesCreate({ parent: null, kind: "crate", name: "Peak time" });
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    await user.click(screen.getByRole("radio", { name: /Crates and folders/ }));
    expect(screen.getByText("Nothing selected")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Export for club" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("checkbox", { name: /Peak time/ }));
    expect(screen.getByRole("button", { name: "Export for club" })).toBeEnabled();
  });

  it("shows a refused target on the target line, by its library code", async () => {
    const { services, user } = await setup();
    vi.spyOn(services.mock.system, "pickFolder").mockResolvedValue("not/a/drive");
    await user.click(screen.getByRole("button", { name: "Choose…" }));
    await user.click(await screen.findByRole("button", { name: "Export for club" }));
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
    screen.getByRole("tab", { name: "Export for club" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "rekordbox XML" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "rekordbox XML" })).toHaveFocus();
    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: "Recordings" })).toHaveAttribute("aria-selected", "true");
  });
});

describe("export labels", () => {
  it("formats sizes and the export folder for each path style", () => {
    expect(formatBytes(1_536_000_000)).toBe("1.5 GB");
    expect(exportFolder("E:\\")).toBe("E:\\MintStudio");
    expect(exportFolder("/Volumes/STICK/")).toBe("/Volumes/STICK/MintStudio");
  });
});
