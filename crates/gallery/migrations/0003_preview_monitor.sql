-- Raise the built-in preview encoding defaults without overwriting customized
-- settings. Only rows still on the old defaults and first revision are updated.
DO $$
DECLARE
    grid_updated boolean;
    large_updated boolean;
BEGIN
    UPDATE preview_profiles
    SET quality = 85
    WHERE name = 'grid' AND format = 'webp' AND quality = 80 AND revision = 1;
    grid_updated := FOUND;
    IF grid_updated AND (
        EXISTS (SELECT 1 FROM cached_previews)
        OR EXISTS (SELECT 1 FROM retired_previews)
    ) THEN
        -- The cached encoding changed, so old files must not remain current.
        UPDATE preview_profiles SET revision = revision + 1 WHERE name = 'grid';
        UPDATE preview_backfill SET cursor = 0, complete = false WHERE singleton;
        INSERT INTO previews (media_id, version, variant)
        SELECT c.media_id, c.version, c.variant
        FROM cached_previews c
        JOIN media m ON m.id = c.media_id AND m.version = c.version AND m.available
        JOIN preview_profiles p ON p.name = 'grid'
        WHERE c.variant IN ('grid', 'video-start')
          AND c.file_suffix <> (
              p.revision::text || '.' ||
              CASE p.format WHEN 'jpeg' THEN 'jpg' ELSE p.format END
          )
        ON CONFLICT DO NOTHING;
        UPDATE previews
        SET attempts = 0, next_at = now(), error = NULL, lease = NULL
        WHERE variant IN ('grid', 'video-start', 'video-middle', 'video-end');
    END IF;

    UPDATE preview_profiles
    SET quality = 92
    WHERE name = 'large' AND format = 'webp' AND quality = 88 AND revision = 1;
    large_updated := FOUND;
    IF large_updated AND (
        EXISTS (SELECT 1 FROM cached_previews WHERE variant = 'large')
        OR EXISTS (SELECT 1 FROM retired_previews WHERE variant = 'large')
    ) THEN
        UPDATE preview_profiles SET revision = revision + 1 WHERE name = 'large';
        UPDATE previews
        SET attempts = 0, next_at = now(), error = NULL, lease = NULL
        WHERE variant = 'large';
    END IF;
END
$$;

-- Covering indexes keep preview progress and cache usage aggregates bounded to
-- the preview inventory and current available media without filesystem scans.
CREATE INDEX cached_previews_progress
ON cached_previews (variant, file_suffix, media_id, version)
INCLUDE (bytes);

CREATE INDEX previews_progress
ON previews (variant, attempts, media_id, version);

CREATE INDEX media_preview_progress
ON media (id)
INCLUDE (version, kind)
WHERE available;
