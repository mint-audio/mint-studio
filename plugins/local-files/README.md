# Local files source plugin

`org.mint.source.local-files` — browse, search, metadata and resolve for audio files in user-chosen folders (mp3 flac wav ogg opus m4a aac aif aiff). Tags come from `music-metadata`; without tags the filename is used (`Artist - Title`). `resolve` returns `{kind: "file", path, format}`.

## Build and test

```
npm install
npm run build   # bundles src/ to dist/server.mjs (the manifest entry)
npm test
```

## Folders

The host passes the granted absolute roots as `folders` in `initialize` and the full new list in `folders.changed`. The plugin keeps no folder setting.

## Guarantees and limits

- Nothing outside a granted folder is read: `.`/`..`/empty/separator segments are refused (`permission_denied`), and a real path outside the root (symlink or junction) is refused when addressed and skipped in listings.
- Dot-files are skipped. There is no watcher: every search rescans, using an mtime+size tag cache, so a first search over a large library is slow.
