CREATE TABLE preview_profiles (
    name text PRIMARY KEY CHECK (name IN ('grid', 'large')),
    format text NOT NULL CHECK (format IN ('jpeg', 'webp', 'avif')),
    quality smallint NOT NULL CHECK (quality BETWEEN 1 AND 100),
    revision bigint NOT NULL DEFAULT 1,
    CHECK (name <> 'large' OR format <> 'jpeg')
);

INSERT INTO preview_profiles (name, format, quality)
VALUES ('grid', 'webp', 80), ('large', 'webp', 88);

ALTER TABLE cached_previews ADD COLUMN file_suffix text NOT NULL DEFAULT '';
ALTER TABLE retired_previews ADD COLUMN file_suffix text NOT NULL DEFAULT '';
ALTER TABLE retired_previews DROP CONSTRAINT retired_previews_pkey;
ALTER TABLE retired_previews ADD PRIMARY KEY (media_id, version, variant, file_suffix);

DROP INDEX cache_lru;
CREATE INDEX cache_lru ON cached_previews (touched)
WHERE variant NOT IN ('grid', 'video-start');
