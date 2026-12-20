ALTER TABLE source_identity RENAME TO gallery_setup;
ALTER TABLE gallery_setup DROP COLUMN identifier;
ALTER TABLE gallery_setup ADD COLUMN mounts jsonb NOT NULL DEFAULT '{}';

ALTER TABLE scans ADD COLUMN source_mounts jsonb;
