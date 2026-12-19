-- Mint Studio library, schema version 3 (docs/library.md, Tables): the analysed key's confidence
-- (analysis-result key.confidence, 0-1), so the UI can mark a guessed key as unsure. Null when the
-- key is, and for tracks analysed before this version until they are analysed again.
ALTER TABLE tracks ADD COLUMN key_confidence REAL;
