-- Mint Studio library, schema version 1 (docs/library.md, Tables).
-- Timestamps are integer milliseconds since the Unix epoch (UTC).

CREATE TABLE meta (
  key TEXT PRIMARY KEY,
  value
) WITHOUT ROWID;

CREATE TABLE tracks (
  id INTEGER PRIMARY KEY,
  uid TEXT NOT NULL UNIQUE,
  content_hash TEXT UNIQUE,
  identity TEXT NOT NULL CHECK (identity IN ('provisional', 'content', 'stale')),
  -- source fields
  title TEXT NOT NULL,
  artist TEXT NOT NULL,
  album TEXT,
  genre TEXT,
  year INTEGER,
  label TEXT,
  source_comment TEXT,
  duration_ms INTEGER,
  artwork TEXT,
  bpm_hint REAL,
  key_hint TEXT,
  extra TEXT,
  -- user overrides of source/analysis fields, JSON object {field: value}
  overrides TEXT NOT NULL DEFAULT '{}',
  -- analysis summary
  bpm REAL,
  key_tonic INTEGER,
  key_mode TEXT,
  energy REAL,
  loudness_lufs REAL,
  grid_trust REAL,
  beats_per_bar INTEGER,
  downbeat_index INTEGER,
  analyzed_at INTEGER,
  analysis_version INTEGER,
  -- effective values, maintained on write
  eff_title TEXT NOT NULL,
  eff_artist TEXT NOT NULL,
  eff_album TEXT,
  eff_genre TEXT,
  eff_year INTEGER,
  eff_label TEXT,
  eff_bpm REAL,
  eff_key INTEGER, -- Camelot sort code: (number - 1) * 2 + (0 for A, 1 for B)
  -- user fields
  rating INTEGER NOT NULL DEFAULT 0,
  colour INTEGER, -- palette index
  comment TEXT NOT NULL DEFAULT '',
  play_count INTEGER NOT NULL DEFAULT 0,
  imported_play_count INTEGER NOT NULL DEFAULT 0,
  total_plays INTEGER GENERATED ALWAYS AS (play_count + imported_play_count) STORED,
  last_played_at INTEGER,
  -- flags, maintained on write
  has_stems INTEGER NOT NULL DEFAULT 0,
  has_cues INTEGER NOT NULL DEFAULT 0,
  has_edits INTEGER NOT NULL DEFAULT 0,
  grid_locked INTEGER NOT NULL DEFAULT 0,
  missing INTEGER NOT NULL DEFAULT 0,
  -- search helpers, maintained on write: names of the track's tags, the primary file name and
  -- case- and diacritic-folded copies of the text fields (NULL when empty)
  tag_names TEXT NOT NULL DEFAULT '',
  file_name TEXT,
  f_title TEXT,
  f_artist TEXT,
  f_album TEXT,
  f_genre TEXT,
  f_label TEXT,
  f_comment TEXT,
  f_file TEXT,
  added_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE INDEX tracks_f_title ON tracks (f_title);
CREATE INDEX tracks_f_artist ON tracks (f_artist);
CREATE INDEX tracks_f_album ON tracks (f_album);
CREATE INDEX tracks_f_genre ON tracks (f_genre);
CREATE INDEX tracks_f_label ON tracks (f_label);
CREATE INDEX tracks_eff_year ON tracks (eff_year);
CREATE INDEX tracks_eff_bpm ON tracks (eff_bpm);
CREATE INDEX tracks_eff_key ON tracks (eff_key);
CREATE INDEX tracks_energy ON tracks (energy);
CREATE INDEX tracks_loudness ON tracks (loudness_lufs);
CREATE INDEX tracks_rating ON tracks (rating);
CREATE INDEX tracks_colour ON tracks (colour);
CREATE INDEX tracks_duration ON tracks (duration_ms);
CREATE INDEX tracks_added_at ON tracks (added_at);
CREATE INDEX tracks_last_played ON tracks (last_played_at);
CREATE INDEX tracks_total_plays ON tracks (total_plays);
CREATE INDEX tracks_has_stems ON tracks (has_stems);

CREATE TABLE track_locations (
  plugin_id TEXT NOT NULL,
  track_id TEXT NOT NULL,
  track TEXT NOT NULL REFERENCES tracks (uid) ON DELETE CASCADE ON UPDATE CASCADE,
  status TEXT NOT NULL CHECK (status IN ('ok', 'missing', 'unavailable')),
  "primary" INTEGER NOT NULL,
  change_token TEXT,
  path TEXT,
  size_bytes INTEGER,
  seen_at INTEGER NOT NULL,
  PRIMARY KEY (plugin_id, track_id)
) WITHOUT ROWID;

CREATE INDEX track_locations_track ON track_locations (track);
CREATE INDEX track_locations_change_token ON track_locations (change_token);
CREATE INDEX track_locations_path ON track_locations (path);
-- rekordbox import matches paths case-insensitively on Windows and macOS.
CREATE INDEX track_locations_path_nocase ON track_locations (path COLLATE NOCASE);
CREATE INDEX track_locations_id_nocase ON track_locations (track_id COLLATE NOCASE);

CREATE TABLE source_watermarks (
  plugin_id TEXT PRIMARY KEY,
  watermark TEXT NOT NULL,
  scanned_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE track_aliases (
  old_uid TEXT PRIMARY KEY,
  uid TEXT NOT NULL
) WITHOUT ROWID;

CREATE INDEX track_aliases_uid ON track_aliases (uid);

CREATE VIRTUAL TABLE tracks_fts USING fts5 (
  title, artist, album, genre, label, comments, tags, file_name,
  tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER tracks_fts_insert AFTER INSERT ON tracks BEGIN
  INSERT INTO tracks_fts (rowid, title, artist, album, genre, label, comments, tags, file_name)
  VALUES (new.id, new.eff_title, new.eff_artist, coalesce(new.eff_album, ''), coalesce(new.eff_genre, ''),
          coalesce(new.eff_label, ''), new.comment || ' ' || coalesce(new.source_comment, ''), new.tag_names,
          coalesce(new.file_name, ''));
END;

CREATE TRIGGER tracks_fts_delete AFTER DELETE ON tracks BEGIN
  DELETE FROM tracks_fts WHERE rowid = old.id;
END;

CREATE TRIGGER tracks_fts_update AFTER UPDATE ON tracks
WHEN old.eff_title IS NOT new.eff_title OR old.eff_artist IS NOT new.eff_artist
  OR old.eff_album IS NOT new.eff_album OR old.eff_genre IS NOT new.eff_genre
  OR old.eff_label IS NOT new.eff_label OR old.comment IS NOT new.comment
  OR old.source_comment IS NOT new.source_comment OR old.tag_names IS NOT new.tag_names
  OR old.file_name IS NOT new.file_name
BEGIN
  DELETE FROM tracks_fts WHERE rowid = old.id;
  INSERT INTO tracks_fts (rowid, title, artist, album, genre, label, comments, tags, file_name)
  VALUES (new.id, new.eff_title, new.eff_artist, coalesce(new.eff_album, ''), coalesce(new.eff_genre, ''),
          coalesce(new.eff_label, ''), new.comment || ' ' || coalesce(new.source_comment, ''), new.tag_names,
          coalesce(new.file_name, ''));
END;

CREATE TABLE tag_categories (
  uid TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  position INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE tags (
  uid TEXT PRIMARY KEY,
  category TEXT NOT NULL REFERENCES tag_categories (uid) ON DELETE CASCADE,
  name TEXT NOT NULL,
  position INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX tags_category ON tags (category, position);

CREATE TABLE track_tags (
  track TEXT NOT NULL REFERENCES tracks (uid) ON DELETE CASCADE ON UPDATE CASCADE,
  tag TEXT NOT NULL REFERENCES tags (uid) ON DELETE CASCADE,
  PRIMARY KEY (track, tag)
) WITHOUT ROWID;

CREATE INDEX track_tags_tag ON track_tags (tag, track);

CREATE TABLE crate_nodes (
  uid TEXT PRIMARY KEY,
  parent TEXT REFERENCES crate_nodes (uid) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('folder', 'crate', 'smart')),
  name TEXT NOT NULL,
  position INTEGER NOT NULL,
  rules TEXT,
  "limit" TEXT
) WITHOUT ROWID;

CREATE INDEX crate_nodes_parent ON crate_nodes (parent, position);

CREATE TABLE crate_entries (
  crate TEXT NOT NULL REFERENCES crate_nodes (uid) ON DELETE CASCADE,
  track TEXT NOT NULL REFERENCES tracks (uid) ON DELETE CASCADE ON UPDATE CASCADE,
  position INTEGER NOT NULL,
  PRIMARY KEY (crate, track)
) WITHOUT ROWID;

CREATE INDEX crate_entries_position ON crate_entries (crate, position);
CREATE INDEX crate_entries_track ON crate_entries (track);

CREATE TABLE history_sessions (
  uid TEXT PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  started_at INTEGER NOT NULL,
  ended_at INTEGER
) WITHOUT ROWID;

CREATE INDEX history_sessions_started ON history_sessions (started_at);

CREATE TABLE history_plays (
  uid TEXT PRIMARY KEY,
  session TEXT REFERENCES history_sessions (uid) ON DELETE CASCADE,
  track TEXT NOT NULL,
  deck INTEGER NOT NULL,
  started_at INTEGER NOT NULL,
  played_ms INTEGER NOT NULL,
  counted INTEGER NOT NULL,
  closed INTEGER NOT NULL DEFAULT 0,
  edit_list TEXT
) WITHOUT ROWID;

CREATE INDEX history_plays_session ON history_plays (session, started_at);
CREATE INDEX history_plays_track ON history_plays (track);

CREATE TABLE cues (
  uid TEXT PRIMARY KEY,
  track TEXT NOT NULL REFERENCES tracks (uid) ON DELETE CASCADE ON UPDATE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('cue', 'hot', 'loop', 'memory')),
  "index" INTEGER,
  name TEXT NOT NULL DEFAULT '',
  colour TEXT,
  position_ms REAL NOT NULL,
  position_beats REAL,
  loop_length_ms REAL,
  loop_length_beats REAL,
  active_loop INTEGER NOT NULL DEFAULT 0,
  UNIQUE (track, kind, "index")
) WITHOUT ROWID;

CREATE INDEX cues_track ON cues (track);

CREATE TABLE grid_overrides (
  track TEXT PRIMARY KEY REFERENCES tracks (uid) ON DELETE CASCADE ON UPDATE CASCADE,
  beats_per_bar INTEGER NOT NULL,
  markers TEXT,
  beats TEXT,
  bpm REAL,
  downbeat_index INTEGER,
  locked INTEGER NOT NULL,
  origin TEXT NOT NULL CHECK (origin IN ('user', 'analysis', 'rekordbox')),
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE edit_lists (
  uid TEXT PRIMARY KEY,
  track TEXT NOT NULL REFERENCES tracks (uid) ON DELETE CASCADE ON UPDATE CASCADE,
  name TEXT NOT NULL,
  position INTEGER NOT NULL,
  beats_per_bar INTEGER NOT NULL,
  regions TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX edit_lists_track ON edit_lists (track, position);

CREATE TABLE clips (
  uid TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  colour INTEGER,
  file TEXT NOT NULL UNIQUE,
  format TEXT NOT NULL CHECK (format IN ('flac', 'wav')),
  sample_rate INTEGER NOT NULL,
  channels INTEGER NOT NULL,
  frames INTEGER NOT NULL,
  -- tempo; both null when unknown (a clip re-registered after recovery)
  bpm REAL,
  beats REAL,
  start_ms REAL NOT NULL,
  beats_per_bar INTEGER NOT NULL,
  key_tonic INTEGER,
  key_mode TEXT,
  origin TEXT NOT NULL CHECK (origin IN ('captured', 'imported')),
  source_track TEXT,
  source_hash TEXT,
  source_stems TEXT,
  source_regions TEXT,
  imported_name TEXT,
  gain_db REAL NOT NULL,
  created_at INTEGER NOT NULL,
  CHECK ((bpm IS NULL) = (beats IS NULL))
) WITHOUT ROWID;

CREATE INDEX clips_source_track ON clips (source_track);

CREATE TABLE pad_presets (
  uid TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  quantize TEXT NOT NULL,
  pads TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE sets (
  uid TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  arrangement TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE jobs (
  uid TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  scope TEXT NOT NULL,
  pid INTEGER NOT NULL,
  state TEXT NOT NULL,
  heartbeat_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX jobs_kind_scope ON jobs (kind, scope);
