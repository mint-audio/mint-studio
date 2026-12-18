import { useServices } from "../../services";
import { MusicFolders } from "./MusicFolders";

/** Where docs/library.md puts the library file on each system (Storage). */
function libraryPlace(): string {
  const platform = typeof navigator === "undefined" ? "" : navigator.platform;
  if (/Win/.test(platform)) return "%APPDATA%\\app.mint.studio\\library";
  if (/Mac/.test(platform)) return "~/Library/Application Support/app.mint.studio/library";
  return "$XDG_DATA_HOME/app.mint.studio/library";
}

/** Library: music folders and scans, rekordbox exchange, and where the library and its backups live. */
export function LibrarySection() {
  const { commands } = useServices();
  return (
    <div className="settings-stack">
      <h4 className="settings-subhead">Music folders</h4>
      <MusicFolders />
      <h4 className="settings-subhead">rekordbox</h4>
      <div className="settings-pair">
        <p className="settings-help">Bring crates, cues and grids in from a rekordbox XML file, or write the library out as one.</p>
        <button type="button" className="studio-button" onClick={() => void commands.run("view.panel.open", { panel: "export" })}>Import or export XML…</button>
      </div>
      <h4 className="settings-subhead">Storage</h4>
      <dl className="settings-facts">
        <div><dt>Library</dt><dd><code className="settings-code">{libraryPlace()}</code></dd></div>
        <div><dt>Backups</dt><dd>On every start and at most once a day, into <code className="settings-code">backups</code> beside it. The 7 newest daily copies are kept, and a damaged library restores itself from the newest good one.</dd></div>
      </dl>
    </div>
  );
}
