-- Reference query shapes for the default first-page and cursor paths.
-- Callers pass the last returned ID/name as the cursor, never an offset.

CREATE FUNCTION album_page(
    before_id bigint DEFAULT NULL,
    page_size integer DEFAULT 72,
    requested_site bigint DEFAULT NULL,
    unscoped_only boolean DEFAULT false
) RETURNS TABLE (id bigint, site_id bigint, name text, media_count bigint)
LANGUAGE sql STABLE AS $$
    WITH page AS MATERIALIZED (
        SELECT a.id, a.site_id, a.name
        FROM tags a
        WHERE a.namespace = 'album'
          AND (before_id IS NULL OR a.id < before_id)
          AND (requested_site IS NULL OR a.site_id = requested_site)
          AND (NOT unscoped_only OR a.site_id IS NULL)
          AND EXISTS (
              SELECT 1 FROM media_tags mt
              JOIN media m ON m.id = mt.media_id
              WHERE mt.tag_id = a.id AND m.available AND m.kind = 'image'
          )
        ORDER BY a.id DESC
        LIMIT LEAST(GREATEST(page_size, 1), 100)
    )
    SELECT p.id, p.site_id, p.name,
           (SELECT count(*) FROM media_tags mt
            JOIN media m ON m.id = mt.media_id
            WHERE mt.tag_id = p.id AND m.available AND m.kind = 'image')
    FROM page p ORDER BY p.id DESC;
$$;

-- A person can be linked directly to an album or appear in its media.
-- Resolve only the requested person, then deduplicate by real album ID.
-- No site-pair reconstruction and no whole-library album CTE.
CREATE FUNCTION person_album_ids(person_id bigint) RETURNS TABLE (album_id bigint)
LANGUAGE sql STABLE AS $$
    SELECT candidate.album_id
    FROM (
        SELECT at.tag_id AS album_id
        FROM media_tags pt
        JOIN media pm ON pm.id = pt.media_id AND pm.available AND pm.kind = 'image'
        JOIN media_tags at ON at.media_id = pm.id AND at.tag_namespace = 'album'
        WHERE pt.tag_id = person_id AND pt.tag_namespace = 'person'
        UNION
        SELECT l.owner_tag_id
        FROM tag_links l
        WHERE l.tag_id = person_id AND l.tag_namespace = 'person' AND l.owner_namespace = 'album'
        UNION
        SELECT l.tag_id
        FROM tag_links l
        WHERE l.owner_tag_id = person_id AND l.owner_namespace = 'person' AND l.tag_namespace = 'album'
    ) candidate
    WHERE EXISTS (
        SELECT 1 FROM media_tags mt JOIN media m ON m.id = mt.media_id
        WHERE mt.tag_id = candidate.album_id AND m.available AND m.kind = 'image'
    );
$$;

CREATE FUNCTION people_page(
    after_name text DEFAULT NULL,
    after_id bigint DEFAULT NULL,
    page_size integer DEFAULT 72
) RETURNS TABLE (id bigint, name text, media_count bigint, album_count bigint)
LANGUAGE sql STABLE AS $$
    WITH page AS MATERIALIZED (
        SELECT p.id, p.name
        FROM tags p
        WHERE p.namespace = 'person'
          AND (after_name IS NULL OR (lower(p.name), p.id) > (after_name, after_id))
        ORDER BY lower(p.name), p.id
        LIMIT LEAST(GREATEST(page_size, 1), 100)
    )
    SELECT p.id, p.name,
           (SELECT count(*) FROM media_tags mt JOIN media m ON m.id = mt.media_id
            WHERE mt.tag_id = p.id AND m.available AND m.kind = 'image'),
           (SELECT count(*) FROM person_album_ids(p.id))
    FROM page p ORDER BY lower(p.name), p.id;
$$;
