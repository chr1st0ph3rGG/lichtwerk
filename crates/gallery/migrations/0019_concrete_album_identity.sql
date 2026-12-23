-- A site is an optional direct relationship, not an inferred album pair.
-- Preserve catalog identities where possible and split formerly shared albums
-- by their actual media scope. Never silently choose between two media sites.
DO $$
BEGIN
    IF EXISTS (
        SELECT r.media_id FROM media_tags r JOIN tags t ON t.id=r.tag_id
        WHERE t.namespace='site' GROUP BY r.media_id HAVING count(*)>1
    ) THEN
        RAISE EXCEPTION 'Catalog contains media with multiple sites. Correct the scan plugin and rebuild the catalog before upgrading.';
    END IF;
END $$;

DO $$
DECLARE stale text;
BEGIN
    FOR stale IN SELECT nspname FROM pg_namespace
                 WHERE nspname ~ '^rebuild_catalog_(old_)?[0-9]+$'
    LOOP
        EXECUTE format('DROP SCHEMA %I CASCADE',stale);
    END LOOP;
END $$;
UPDATE scans SET state='failed',finished_at=now(),error='Catalog schema changed. Start another scan.'
WHERE state IN ('queued','running');

DROP TRIGGER site_album_counts_insert ON media_tags;
DROP TRIGGER site_album_counts_delete ON media_tags;
DROP TRIGGER site_album_counts_media_update ON media;
DROP FUNCTION site_album_counts_insert();
DROP FUNCTION site_album_counts_delete();
DROP FUNCTION site_album_counts_media_update();
DROP TABLE site_album_counts;

ALTER TABLE tags
    ADD COLUMN site_id bigint,
    ADD COLUMN site_namespace text GENERATED ALWAYS AS ('site'::text) STORED,
    ADD COLUMN site_key bigint GENERATED ALWAYS AS (COALESCE(site_id,0::bigint)) STORED,
    ADD CONSTRAINT tags_scope CHECK (namespace='album' OR site_id IS NULL),
    ADD CONSTRAINT tags_typed_id UNIQUE (id,namespace),
    ADD CONSTRAINT tags_scoped_id UNIQUE (id,site_key),
    ADD CONSTRAINT tags_site_fk FOREIGN KEY (site_id,site_namespace) REFERENCES tags(id,namespace);
ALTER TABLE tags DROP CONSTRAINT tags_namespace_tag_key_key;
ALTER TABLE tags ADD CONSTRAINT tags_scoped_key UNIQUE NULLS NOT DISTINCT (namespace,site_id,tag_key);

ALTER TABLE media
    ADD COLUMN site_id bigint,
    ADD COLUMN site_namespace text GENERATED ALWAYS AS ('site'::text) STORED,
    ADD COLUMN site_key bigint GENERATED ALWAYS AS (COALESCE(site_id,0::bigint)) STORED,
    ADD COLUMN site_imported boolean NOT NULL DEFAULT false,
    ADD COLUMN site_lua_managed boolean NOT NULL DEFAULT false,
    ADD COLUMN site_position bigint,
    ADD CONSTRAINT media_scoped_id UNIQUE (id,site_key),
    ADD CONSTRAINT media_site_fk FOREIGN KEY (site_id,site_namespace) REFERENCES tags(id,namespace),
    ADD CONSTRAINT media_site_origin CHECK (
        (site_id IS NOT NULL OR (NOT site_imported AND NOT site_lua_managed AND site_position IS NULL))
        AND (NOT site_lua_managed OR site_imported)
    );

UPDATE media m SET site_id=t.id,site_imported=r.imported,site_lua_managed=r.lua_managed,site_position=r.position
FROM media_tags r JOIN tags t ON t.id=r.tag_id AND t.namespace='site'
WHERE m.id=r.media_id;

-- One real album per actual scope, including a standalone scope. The old
-- ID stays with the first scope (prefer the standalone album if present).
-- The mapping also includes fallback album metadata on media whose
-- assignment was manually removed.
CREATE TEMP TABLE album_scope_map ON COMMIT DROP AS
WITH scopes AS (
    SELECT r.tag_id AS old_id,m.site_id,m.site_key
    FROM media_tags r JOIN tags a ON a.id=r.tag_id AND a.namespace='album'
    JOIN media m ON m.id=r.media_id
    UNION
    SELECT m.album_id,m.site_id,m.site_key FROM media m
    JOIN tags a ON a.id=m.album_id AND a.namespace='album'
    UNION
    SELECT a.id,t.id,COALESCE(t.id,0::bigint) FROM tags a
    LEFT JOIN (tag_links l JOIN tags t ON t.id=l.tag_id AND t.namespace='site')
      ON l.owner_tag_id=a.id
    WHERE a.namespace='album'
    AND NOT EXISTS (SELECT 1 FROM media_tags r WHERE r.tag_id=a.id)
    AND NOT EXISTS (SELECT 1 FROM media m WHERE m.album_id=a.id)
), numbered AS (
    SELECT *,row_number() OVER (PARTITION BY old_id ORDER BY site_key) AS ordinal FROM scopes
)
SELECT old_id,site_id,site_key,
       CASE WHEN ordinal=1 THEN old_id ELSE nextval('tags_id_seq') END AS new_id
FROM numbered;
CREATE UNIQUE INDEX ON album_scope_map(old_id,site_key);
CREATE INDEX ON album_scope_map(new_id);

-- Snapshot old album labels/metadata before replacing the old identities.
CREATE TEMP TABLE old_album_links ON COMMIT DROP AS
SELECT l.* FROM tag_links l
WHERE EXISTS (SELECT 1 FROM album_scope_map a WHERE a.old_id=l.owner_tag_id OR a.old_id=l.tag_id);
CREATE TEMP TABLE old_album_covers ON COMMIT DROP AS
SELECT c.* FROM tag_covers c WHERE EXISTS (SELECT 1 FROM album_scope_map a WHERE a.old_id=c.tag_id);

UPDATE tags a SET site_id=s.site_id
FROM album_scope_map s WHERE a.id=s.old_id AND s.new_id=s.old_id;
INSERT INTO tags(id,namespace,name,tag_key,description,source_path,source_person_id,manual_order,lua_description,site_id)
SELECT s.new_id,a.namespace,a.name,a.tag_key,a.description,a.source_path,a.source_person_id,
       a.manual_order,a.lua_description,s.site_id
FROM album_scope_map s JOIN tags a ON a.id=s.old_id WHERE s.new_id<>s.old_id;

-- Move canonical memberships and fallback metadata to the appropriate IDs.
UPDATE media_tags r SET tag_id=s.new_id
FROM media m JOIN album_scope_map s ON s.site_key=m.site_key
WHERE r.media_id=m.id AND r.tag_id=s.old_id AND s.old_id<>s.new_id;
UPDATE media m SET album_id=s.new_id FROM album_scope_map s
WHERE m.album_id=s.old_id AND m.site_key=s.site_key AND s.old_id<>s.new_id;

-- Preserve independent tag labels on split albums, except Site links (which
-- are now intrinsic). Imported album/person labels are removed; the relationship is
-- derived from actual available photo memberships instead.
DELETE FROM tag_links l USING tags a,tags t
WHERE a.id=l.owner_tag_id AND t.id=l.tag_id
  AND ((a.namespace='album' AND t.namespace='site') OR (a.namespace='site' AND t.namespace='album'));
INSERT INTO tag_links(owner_tag_id,tag_id,imported)
SELECT s.new_id,l.tag_id,l.imported
FROM old_album_links l JOIN album_scope_map s ON s.old_id=l.owner_tag_id
JOIN tags t ON t.id=l.tag_id
WHERE t.namespace NOT IN ('site','album')
  AND NOT (l.imported AND t.namespace='person')
ON CONFLICT DO NOTHING;
INSERT INTO tag_links(owner_tag_id,tag_id,imported)
SELECT l.owner_tag_id,s.new_id,l.imported
FROM old_album_links l JOIN album_scope_map s ON s.old_id=l.tag_id
JOIN tags t ON t.id=l.owner_tag_id WHERE t.namespace NOT IN ('site','album')
ON CONFLICT DO NOTHING;
DELETE FROM tag_links l USING tags a,tags p
WHERE a.id=l.owner_tag_id AND a.namespace='album' AND p.id=l.tag_id
  AND p.namespace='person' AND l.imported;

-- Copy real per-site user state onto the concrete album. Global metadata is
-- retained for standalone albums; scoped covers use their former own state.
DELETE FROM tag_covers c USING album_scope_map s WHERE c.tag_id=s.old_id AND s.old_id=s.new_id;
INSERT INTO tag_covers(tag_id,automatic_media_id,selected_media_id,image,crop,lua_image,lua_media_id)
SELECT s.new_id,
       CASE WHEN s.site_id IS NULL THEN g.automatic_media_id ELSE c.automatic_media_id END,
       CASE WHEN s.site_id IS NULL THEN g.selected_media_id ELSE c.selected_media_id END,
       CASE WHEN s.site_id IS NULL THEN g.image ELSE c.image END,
       CASE WHEN s.site_id IS NULL THEN g.crop ELSE c.crop END,
       g.lua_image,
       CASE WHEN g.lua_media_id IS NULL OR EXISTS (
           SELECT 1 FROM media m WHERE m.id=g.lua_media_id AND m.site_id IS NOT DISTINCT FROM s.site_id
       ) THEN g.lua_media_id END
FROM album_scope_map s LEFT JOIN old_album_covers g ON g.tag_id=s.old_id
LEFT JOIN site_album_covers c ON (c.site_id,c.album_id)=(s.site_id,s.old_id)
WHERE g.tag_id IS NOT NULL OR c.album_id IS NOT NULL;
UPDATE tags a SET manual_order=COALESCE(o.manual_order,false)
FROM album_scope_map s LEFT JOIN site_album_orders o ON (o.site_id,o.album_id)=(s.site_id,s.old_id)
WHERE a.id=s.new_id AND s.site_id IS NOT NULL;
UPDATE media_tags r SET position=p.position
FROM album_scope_map s LEFT JOIN site_album_positions p
  ON (p.site_id,p.album_id)=(s.site_id,s.old_id)
WHERE s.site_id IS NOT NULL AND r.tag_id=s.new_id AND r.media_id=p.media_id;
UPDATE media_tags r SET position=NULL FROM album_scope_map s
WHERE s.site_id IS NOT NULL AND r.tag_id=s.new_id AND NOT EXISTS (
    SELECT 1 FROM site_album_positions p
    WHERE (p.site_id,p.album_id,p.media_id)=(s.site_id,s.old_id,r.media_id)
);
DROP TABLE site_album_positions,site_album_orders,site_album_covers;

-- Site edges now have one source of truth. A read view includes them in
-- ordinary tag filters; the table below stores only other edges.
DELETE FROM media_tags r USING tags t WHERE r.tag_id=t.id AND t.namespace='site';
ALTER TABLE media_tags ADD COLUMN tag_namespace text, ADD COLUMN album_site_key bigint;
UPDATE media_tags r SET tag_namespace=t.namespace,
    album_site_key=CASE WHEN t.namespace='album' THEN t.site_key END
FROM tags t WHERE r.tag_id=t.id;
ALTER TABLE media_tags ALTER COLUMN tag_namespace SET NOT NULL,
    ADD CONSTRAINT media_tags_not_site CHECK (tag_namespace<>'site'),
    ADD CONSTRAINT media_tags_album_key CHECK ((tag_namespace='album')=(album_site_key IS NOT NULL)),
    ADD CONSTRAINT media_tags_typed_tag FOREIGN KEY (tag_id,tag_namespace) REFERENCES tags(id,namespace) ON DELETE CASCADE,
    ADD CONSTRAINT media_tags_album_scope FOREIGN KEY (tag_id,album_site_key) REFERENCES tags(id,site_key),
    ADD CONSTRAINT media_tags_media_scope FOREIGN KEY (media_id,album_site_key) REFERENCES media(id,site_key);

ALTER TABLE tag_links ADD COLUMN owner_namespace text,ADD COLUMN tag_namespace text;
UPDATE tag_links l SET owner_namespace=a.namespace,tag_namespace=t.namespace
FROM tags a,tags t WHERE a.id=l.owner_tag_id AND t.id=l.tag_id;
ALTER TABLE tag_links ALTER COLUMN owner_namespace SET NOT NULL,ALTER COLUMN tag_namespace SET NOT NULL,
    ADD CONSTRAINT tag_links_owner_type FOREIGN KEY (owner_tag_id,owner_namespace) REFERENCES tags(id,namespace) ON DELETE CASCADE,
    ADD CONSTRAINT tag_links_tag_type FOREIGN KEY (tag_id,tag_namespace) REFERENCES tags(id,namespace) ON DELETE CASCADE,
    ADD CONSTRAINT tag_links_no_album_site CHECK (
        NOT ((owner_namespace='album' AND tag_namespace='site') OR (owner_namespace='site' AND tag_namespace='album'))
    );

CREATE INDEX tags_site_albums ON tags(site_id,id DESC) WHERE namespace='album';
CREATE INDEX media_site ON media(site_id,id DESC) WHERE available;
CREATE INDEX media_tags_person_by_tag ON media_tags(tag_id,media_id) WHERE tag_namespace='person';
CREATE INDEX media_tags_album_by_media ON media_tags(media_id,tag_id) WHERE tag_namespace='album';

CREATE VIEW media_tag_assignments AS
SELECT media_id,tag_id,tag_namespace,imported,lua_managed,position FROM media_tags
UNION ALL SELECT id,site_id,'site'::text,site_imported,site_lua_managed,site_position FROM media WHERE site_id IS NOT NULL;
CREATE VIEW tag_assignments AS
SELECT owner_tag_id,tag_id,imported FROM tag_links
UNION ALL SELECT id,site_id,false FROM tags WHERE namespace='album' AND site_id IS NOT NULL;
