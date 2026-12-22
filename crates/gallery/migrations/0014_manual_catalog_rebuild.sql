ALTER TABLE scans ADD COLUMN rebuild boolean NOT NULL DEFAULT false;

-- A rebuild replaces the catalog before workers remove its old cache files.
CREATE TABLE retired_previews (
    media_id bigint NOT NULL,
    version bigint NOT NULL,
    variant text NOT NULL,
    PRIMARY KEY (media_id, version, variant)
);
