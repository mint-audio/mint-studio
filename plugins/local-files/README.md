# Local files source plugin

`org.mint.source.local-files` — browse, search, metadata, resolve, `index` and `locate` (plugin API revision 1) for audio files in user-chosen folders (mp3 flac wav ogg opus m4a aac aif aiff). Tags come from `music-metadata`; without tags the filename is used (`Artist - Title`), and with neither `artist` is `""` (never a placeholder). `resolve` returns `{kind: "file", path, format}`.

## Build and test

```
npm install
npm run build   # bundles src/ to dist/server.mjs (the manifest entry)
npm test
npm run bench   # search and index timing over 5,000 generated files
```

## Folders

The host passes the granted absolute roots as `folders` in `initialize` and the full new list in `folders.changed`. The plugin keeps no folder setting.

## Index

- `src/store.ts` keeps every audio file of every granted folder (tags, size, change token, first-seen time) in `index.json` in the plugin-data folder (`MINT_STUDIO_PLUGIN_DATA`, written by temporary file and rename). Without that folder the index lives in memory for the run. A version 1 index (which stored "Unknown artist" for files with no artist) is kept, but every file's tags are read again on the next walk and reported as changed.
- On start, and whenever a folder is granted or comes back, the folder is walked; only files whose `<mtime ns>-<size>` changed have their tags read again. Search reads the index, not the disk. Browsing lists folders from the disk and takes tags from the index.
- `src/watch.ts` watches each folder recursively. Events are hints: the named paths are reread after 300 ms of quiet (at most 2 s), and `library.changed` carries the `added`/`changed`/`removed` ids, or nothing when a list would pass 1000.
- `library.scan`: every change takes a sequence number; the watermark is `<index epoch>.<sequence>` taken when the scan starts, removals are kept as tombstones (the newest 100,000), and a watermark from another index or from before the oldest tombstone gets `reset`. Cursors are keyset positions, so changes during a scan neither skip nor repeat tracks.
- A granted folder that cannot be read (an unplugged drive, a moved folder) is checked every 2 s. Its tracks stay in the index and in scans; search leaves them out and `track.get` answers `unavailable` until it is back, when it is reindexed (with ids unchanged). Only revoking a folder removes its tracks.

## Metadata

Revision 1 fields: `genre`, `year`, `label`, `comment`, `remixer`, `trackNumber` from the tags; `format` from the extension; `bitrate` and `sampleRate` from the stream; `fileSize`, `dateAdded` (when the plugin first saw the file) and `contentChangeToken` from the index. A JPEG, PNG or WebP cover of at most 4 MiB in the tags sets `artworkEmbedded`, and `track.artwork` returns its bytes; covers are never written to disk.

## Guarantees and limits

- Nothing outside a granted folder is read: `.`/`..`/empty/separator segments are refused (`permission_denied`), and a real path outside the root (symlink or junction) is refused when addressed and skipped in listings and the index. `track.locate` accepts a path below the folder as granted or below its real path.
- Dot-files are skipped, and are `not_found` by id or path.
- A folder unmounted on Linux usually leaves an empty mount point behind; that reads as an empty folder, and its tracks are reported removed.
