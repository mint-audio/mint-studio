-- Mint Studio library, schema version 2 (docs/library.md, Tables): the source reports the cover
-- inside the audio file's tags (plugin-api Track.artworkEmbedded); the app shell fetches it with
-- the source's track.artwork. 1 or 0.
ALTER TABLE tracks ADD COLUMN artwork_embedded INTEGER NOT NULL DEFAULT 0;
