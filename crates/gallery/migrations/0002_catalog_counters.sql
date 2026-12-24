-- Derived catalog counters stored on tags. The media/tag relationships remain
-- authoritative; these columns are maintained when catalog rows change.
ALTER TABLE tags
    ADD COLUMN image_count bigint NOT NULL DEFAULT 0,
    ADD COLUMN video_count bigint NOT NULL DEFAULT 0,
    ADD COLUMN album_count bigint NOT NULL DEFAULT 0;

-- Durable affected-tag set for scans. Rows are written in the same transaction
-- as catalog changes and drained in bounded batches.
CREATE TABLE pending_tag_counters (
    tag_id bigint PRIMARY KEY
);

CREATE FUNCTION refresh_tag_counters(seed_ids bigint[]) RETURNS void
LANGUAGE sql
AS $$
WITH seeds AS (
    SELECT DISTINCT seed_id AS id
    FROM unnest(seed_ids) AS seed_id
    WHERE seed_id IS NOT NULL
),
album_seeds AS (
    SELECT t.id, t.site_id
    FROM seeds s
    JOIN tags t ON t.id = s.id AND t.namespace = 'album'
),
expanded AS (
    SELECT id FROM seeds
    UNION
    SELECT site_id FROM album_seeds WHERE site_id IS NOT NULL
    UNION
    SELECT CASE WHEN l.owner_tag_id = a.id THEN l.tag_id ELSE l.owner_tag_id END
    FROM album_seeds a
    JOIN tag_links l
      ON (l.owner_tag_id = a.id AND l.owner_namespace = 'album' AND l.tag_namespace = 'person')
      OR (l.tag_id = a.id AND l.tag_namespace = 'album' AND l.owner_namespace = 'person')
    JOIN tags p
      ON p.id = CASE WHEN l.owner_tag_id = a.id THEN l.tag_id ELSE l.owner_tag_id END
     AND p.namespace = 'person'
),
targets AS (
    SELECT DISTINCT id FROM expanded
),
person_media AS (
    SELECT mt.tag_id AS person_id,
           count(*) FILTER (WHERE m.kind = 'image') AS images,
           count(*) FILTER (WHERE m.kind = 'video') AS videos
    FROM targets tg
    JOIN tags pt ON pt.id = tg.id AND pt.namespace = 'person'
    JOIN media_tags mt ON mt.tag_id = pt.id AND mt.tag_namespace = 'person'
    JOIN media m ON m.id = mt.media_id AND m.available
    GROUP BY mt.tag_id
),
person_albums AS (
    SELECT person_id, count(DISTINCT album_id) AS albums
    FROM (
        SELECT pt.id AS person_id, am.tag_id AS album_id
        FROM targets tg
        JOIN tags pt ON pt.id = tg.id AND pt.namespace = 'person'
        JOIN media_tags pm ON pm.tag_id = pt.id AND pm.tag_namespace = 'person'
        JOIN media m ON m.id = pm.media_id AND m.available AND m.kind = 'image'
        JOIN media_tags am ON am.media_id = m.id AND am.tag_namespace = 'album'
        UNION ALL
        SELECT pt.id, a.id
        FROM targets tg
        JOIN tags pt ON pt.id = tg.id AND pt.namespace = 'person'
        JOIN tag_links l
          ON (l.owner_tag_id = pt.id AND l.owner_namespace = 'person' AND l.tag_namespace = 'album')
          OR (l.tag_id = pt.id AND l.tag_namespace = 'person' AND l.owner_namespace = 'album')
        JOIN tags a
          ON a.id = CASE WHEN l.owner_tag_id = pt.id THEN l.tag_id ELSE l.owner_tag_id END
         AND a.namespace = 'album'
        WHERE EXISTS (
            SELECT 1
            FROM media_tags r
            JOIN media m ON m.id = r.media_id
            WHERE r.tag_id = a.id AND r.tag_namespace = 'album'
              AND m.available AND m.kind = 'image'
        )
    ) associations
    GROUP BY person_id
),
album_media AS (
    SELECT mt.tag_id AS album_id, count(*) AS images
    FROM targets tg
    JOIN tags al ON al.id = tg.id AND al.namespace = 'album'
    JOIN media_tags mt ON mt.tag_id = al.id AND mt.tag_namespace = 'album'
    JOIN media m ON m.id = mt.media_id AND m.available AND m.kind = 'image'
    GROUP BY mt.tag_id
),
site_albums AS (
    SELECT st.id AS site_id, count(*) AS albums
    FROM targets tg
    JOIN tags st ON st.id = tg.id AND st.namespace = 'site'
    JOIN tags al ON al.site_id = st.id AND al.namespace = 'album'
    WHERE EXISTS (
        SELECT 1
        FROM media_tags r
        JOIN media m ON m.id = r.media_id
        WHERE r.tag_id = al.id AND r.tag_namespace = 'album'
          AND m.available AND m.kind = 'image'
    )
    GROUP BY st.id
),
computed AS (
    SELECT t.id,
           CASE WHEN t.namespace = 'person' THEN COALESCE(pm.images, 0)
                WHEN t.namespace = 'album' THEN COALESCE(am.images, 0)
                ELSE 0 END AS image_count,
           CASE WHEN t.namespace = 'person' THEN COALESCE(pm.videos, 0)
                ELSE 0 END AS video_count,
           CASE WHEN t.namespace = 'person' THEN COALESCE(pa.albums, 0)
                WHEN t.namespace = 'site' THEN COALESCE(sa.albums, 0)
                ELSE 0 END AS album_count
    FROM targets tg
    JOIN tags t ON t.id = tg.id
    LEFT JOIN person_media pm ON pm.person_id = t.id
    LEFT JOIN person_albums pa ON pa.person_id = t.id
    LEFT JOIN album_media am ON am.album_id = t.id
    LEFT JOIN site_albums sa ON sa.site_id = t.id
)
UPDATE tags t
SET image_count = c.image_count,
    video_count = c.video_count,
    album_count = c.album_count
FROM computed c
WHERE t.id = c.id
  AND (t.image_count IS DISTINCT FROM c.image_count
       OR t.video_count IS DISTINCT FROM c.video_count
       OR t.album_count IS DISTINCT FROM c.album_count)
$$;

CREATE FUNCTION refresh_or_queue_tag_counters(seed_ids bigint[]) RETURNS void
LANGUAGE plpgsql
AS $$
BEGIN
    IF seed_ids IS NULL OR cardinality(seed_ids) = 0 THEN
        RETURN;
    END IF;
    IF current_setting('gallery.defer_counters', true) = 'on' THEN
        INSERT INTO pending_tag_counters(tag_id)
        SELECT DISTINCT seed_id
        FROM unnest(seed_ids) AS seed_id
        WHERE seed_id IS NOT NULL
        ON CONFLICT(tag_id) DO NOTHING;
    ELSE
        PERFORM refresh_tag_counters(seed_ids);
    END IF;
END
$$;

CREATE FUNCTION tags_site_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT s.site_id
        FROM (
            SELECT o.site_id
            FROM old_rows o
            JOIN new_rows n ON n.id = o.id
            WHERE o.namespace = 'album'
              AND o.site_id IS DISTINCT FROM n.site_id
              AND o.site_id IS NOT NULL
            UNION
            SELECT n.site_id
            FROM old_rows o
            JOIN new_rows n ON n.id = o.id
            WHERE n.namespace = 'album'
              AND o.site_id IS DISTINCT FROM n.site_id
              AND n.site_id IS NOT NULL
        ) s
    ));
    RETURN NULL;
END
$$;

CREATE FUNCTION tags_delete_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT DISTINCT o.site_id
        FROM old_rows o
        WHERE o.namespace = 'album' AND o.site_id IS NOT NULL
    ));
    RETURN NULL;
END
$$;

CREATE FUNCTION tag_links_insert_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT owner_tag_id
        FROM new_rows
        WHERE owner_namespace = 'person' AND tag_namespace = 'album'
        UNION
        SELECT tag_id
        FROM new_rows
        WHERE owner_namespace = 'album' AND tag_namespace = 'person'
    ));
    RETURN NULL;
END
$$;

CREATE FUNCTION tag_links_delete_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT owner_tag_id
        FROM old_rows
        WHERE owner_namespace = 'person' AND tag_namespace = 'album'
        UNION
        SELECT tag_id
        FROM old_rows
        WHERE owner_namespace = 'album' AND tag_namespace = 'person'
    ));
    RETURN NULL;
END
$$;

CREATE FUNCTION media_availability_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT DISTINCT mt.tag_id
        FROM old_rows o
        JOIN new_rows n ON n.id = o.id
        JOIN media_tags mt ON mt.media_id = n.id
        WHERE (o.available IS DISTINCT FROM n.available OR o.kind IS DISTINCT FROM n.kind)
          AND mt.tag_namespace IN ('person', 'album')
    ));
    RETURN NULL;
END
$$;

CREATE FUNCTION media_tags_insert_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT tag_id
        FROM new_rows
        WHERE tag_namespace IN ('person', 'album')
        UNION
        SELECT p.tag_id
        FROM new_rows n
        JOIN media m ON m.id = n.media_id AND m.available AND m.kind = 'image'
        JOIN media_tags p ON p.media_id = n.media_id AND p.tag_namespace = 'person'
        WHERE n.tag_namespace = 'album'
    ));
    RETURN NULL;
END
$$;

CREATE FUNCTION media_tags_delete_counter_trigger() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM refresh_or_queue_tag_counters(ARRAY(
        SELECT tag_id
        FROM old_rows
        WHERE tag_namespace IN ('person', 'album')
        UNION
        SELECT p.tag_id
        FROM old_rows o
        JOIN media m ON m.id = o.media_id AND m.available AND m.kind = 'image'
        JOIN media_tags p ON p.media_id = o.media_id AND p.tag_namespace = 'person'
        WHERE o.tag_namespace = 'album'
    ));
    RETURN NULL;
END
$$;

-- Reinstalled after a catalog rebuild swaps staging tables into public.
CREATE FUNCTION install_catalog_counter_triggers() RETURNS void
LANGUAGE plpgsql
AS $$
BEGIN
    EXECUTE 'DROP TRIGGER IF EXISTS tags_site_counter ON public.tags';
    EXECUTE 'CREATE TRIGGER tags_site_counter AFTER UPDATE ON public.tags
             REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows
             FOR EACH STATEMENT EXECUTE FUNCTION tags_site_counter_trigger()';
    EXECUTE 'DROP TRIGGER IF EXISTS tags_delete_counter ON public.tags';
    EXECUTE 'CREATE TRIGGER tags_delete_counter AFTER DELETE ON public.tags
             REFERENCING OLD TABLE AS old_rows
             FOR EACH STATEMENT EXECUTE FUNCTION tags_delete_counter_trigger()';
    EXECUTE 'DROP TRIGGER IF EXISTS tag_links_insert_counter ON public.tag_links';
    EXECUTE 'CREATE TRIGGER tag_links_insert_counter AFTER INSERT ON public.tag_links
             REFERENCING NEW TABLE AS new_rows
             FOR EACH STATEMENT EXECUTE FUNCTION tag_links_insert_counter_trigger()';
    EXECUTE 'DROP TRIGGER IF EXISTS tag_links_delete_counter ON public.tag_links';
    EXECUTE 'CREATE TRIGGER tag_links_delete_counter AFTER DELETE ON public.tag_links
             REFERENCING OLD TABLE AS old_rows
             FOR EACH STATEMENT EXECUTE FUNCTION tag_links_delete_counter_trigger()';
    EXECUTE 'DROP TRIGGER IF EXISTS media_availability_counter ON public.media';
    EXECUTE 'CREATE TRIGGER media_availability_counter AFTER UPDATE ON public.media
             REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows
             FOR EACH STATEMENT EXECUTE FUNCTION media_availability_counter_trigger()';
    EXECUTE 'DROP TRIGGER IF EXISTS media_tags_insert_counter ON public.media_tags';
    EXECUTE 'CREATE TRIGGER media_tags_insert_counter AFTER INSERT ON public.media_tags
             REFERENCING NEW TABLE AS new_rows
             FOR EACH STATEMENT EXECUTE FUNCTION media_tags_insert_counter_trigger()';
    EXECUTE 'DROP TRIGGER IF EXISTS media_tags_delete_counter ON public.media_tags';
    EXECUTE 'CREATE TRIGGER media_tags_delete_counter AFTER DELETE ON public.media_tags
             REFERENCING OLD TABLE AS old_rows
             FOR EACH STATEMENT EXECUTE FUNCTION media_tags_delete_counter_trigger()';
END
$$;

SELECT refresh_tag_counters(ARRAY(SELECT id FROM tags));
SELECT install_catalog_counter_triggers();
