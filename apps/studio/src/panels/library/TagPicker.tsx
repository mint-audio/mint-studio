import { useState } from "react";
import type { LibraryTrack, TagCatalog, Uid } from "../../bridge/library";

export interface TagPickerProps {
  readonly tracks: readonly LibraryTrack[];
  readonly catalog: TagCatalog;
  readonly onChange: (tag: Uid, on: boolean) => void;
  /** Makes a tag in a category and puts it on the tracks. */
  readonly onCreate: (category: Uid, name: string) => void;
}

/**
 * A tag category's name as the picker says it: "Genre tags", so a tag category named like a column (the files' Genre) reads as the DJ's
 * own tags and not the file field.
 */
export const tagCategoryName = (name: string): string => (/\btags?$/i.test(name) ? name : `${name} tags`);

/** The tag checklist of the tags cell (Studio): one checkbox per tag, by category; a change tags every track it was opened for. */
export function TagPicker({ tracks, catalog, onChange, onCreate }: TagPickerProps) {
  const [category, setCategory] = useState<Uid>(catalog.categories[0]?.uid ?? "");
  const [name, setName] = useState("");
  const create = () => {
    const trimmed = name.trim();
    if (!trimmed || !category) return;
    onCreate(category, trimmed);
    setName("");
  };
  return (
    <div className="lib-tagpicker">
      {catalog.categories.filter((one) => one.tags.length > 0).map((one) => (
        <fieldset key={one.uid} className="lib-tagpicker-group">
          <legend className="section-label">{tagCategoryName(one.name)}</legend>
          {one.tags.map((tag) => {
            const having = tracks.filter((track) => track.user.tags.includes(tag.uid)).length;
            const checked = having === tracks.length && tracks.length > 0;
            return (
              <label key={tag.uid} className="lib-check">
                <input
                  type="checkbox"
                  checked={checked}
                  ref={(input) => { if (input) input.indeterminate = having > 0 && !checked; }}
                  onChange={() => onChange(tag.uid, !checked)}
                />
                <span>{tag.name}</span>
                {having > 0 && !checked ? <span className="lib-dim">{having} of {tracks.length}</span> : null}
              </label>
            );
          })}
        </fieldset>
      ))}
      {catalog.categories.length > 0 ? (
        <form className="lib-tagpicker-new" onSubmit={(event) => { event.preventDefault(); create(); }}>
          <select className="studio-input" aria-label="Category of the new tag" value={category} onChange={(event) => setCategory(event.target.value)}>
            {catalog.categories.map((one) => <option key={one.uid} value={one.uid}>{tagCategoryName(one.name)}</option>)}
          </select>
          <input className="studio-input" aria-label="New tag name" placeholder="New tag" maxLength={64} value={name} onChange={(event) => setName(event.target.value)} />
          <button type="submit" className="studio-button" disabled={!name.trim()}>Add</button>
        </form>
      ) : <p className="lib-popover-note">The library has no tag categories.</p>}
    </div>
  );
}
