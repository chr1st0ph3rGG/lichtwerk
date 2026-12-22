-- Directories the scanner could not read stay excluded from missing-file
-- reconciliation for that scan, and are reported through the scan status.
CREATE TABLE scan_skips (
    scan_id bigint NOT NULL REFERENCES scans ON DELETE CASCADE,
    path text NOT NULL,
    error text NOT NULL,
    PRIMARY KEY (scan_id, path)
);

-- Imported person tags keep the folder-derived identity in source_key so a
-- renamed display name still resolves to the same person on later scans.
ALTER TABLE tags ADD COLUMN source_key text;
CREATE UNIQUE INDEX tags_namespace_source_key
    ON tags (namespace, source_key)
    WHERE source_key IS NOT NULL;
