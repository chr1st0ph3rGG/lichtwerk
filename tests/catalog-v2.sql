-- Run with PostgreSQL 17 in a disposable database:
-- psql -X -v ON_ERROR_STOP=1 "$DATABASE_URL" -f tests/catalog-v2.sql
BEGIN;
CREATE SCHEMA catalog_v2_test;
SET LOCAL search_path TO catalog_v2_test, public;
\ir ../crates/gallery/catalog-v2/schema.sql
\ir ../crates/gallery/catalog-v2/queries.sql
\ir ../crates/gallery/catalog-v2/writes.sql

INSERT INTO tags (id, namespace, name, tag_key, site_id) VALUES
    (1, 'site', 'Site A', 'name:site a', NULL),
    (2, 'site', 'Site B', 'name:site b', NULL),
    (3, 'person', 'Ada', 'name:ada', NULL),
    (4, 'person', 'Bea', 'name:bea', NULL),
    (5, '', 'Travel', 'name:travel', NULL),
    (10, 'album', 'Trip', 'name:trip', 1),
    (11, 'album', 'Trip', 'name:trip', 2),
    (12, 'album', 'Trip', 'name:trip', NULL),
    (13, 'album', 'Empty', 'name:empty', NULL);

INSERT INTO media (id, path, name, filename_order, kind, size, modified_ns, last_scan, site_id)
VALUES
    (1, 'a.jpg', 'a', 'a', 'image', 1, 1, 1, 1),
    (2, 'b.jpg', 'b', 'b', 'image', 1, 2, 1, 2),
    (3, 'c.jpg', 'c', 'c', 'image', 1, 3, 1, NULL),
    (4, 'd.jpg', 'd', 'd', 'image', 1, 4, 1, NULL),
    (5, 'e.mp4', 'e', 'e', 'video', 1, 5, 1, 1),
    (6, 'f.jpg', 'f', 'f', 'image', 1, 6, 1, 2);

UPDATE media SET available = false WHERE id = 6;
-- Fixtures used explicit IDs; let the write functions allocate beyond them.
SELECT setval(pg_get_serial_sequence('tags', 'id'), (SELECT max(id) FROM tags));
INSERT INTO media_tags (media_id, tag_id, tag_namespace, album_site_key) VALUES
    (1, 10, 'album', 1),
    (2, 11, 'album', 2),
    (3, 12, 'album', 0),
    (5, 10, 'album', 1),
    (6, 11, 'album', 2),
    (1, 3, 'person', NULL),
    (1, 4, 'person', NULL),
    (3, 3, 'person', NULL),
    (1, 5, '', NULL),
    (4, 5, '', NULL);
INSERT INTO tag_links (owner_tag_id, owner_namespace, tag_id, tag_namespace) VALUES
    (10, 'album', 3, 'person'), -- Ada is both on the album and its media.
    (11, 'album', 3, 'person'), -- Independent album-only label.
    (13, 'album', 3, 'person'); -- Empty albums do not become gallery cards.

INSERT INTO tag_covers (tag_id, selected_media_id) VALUES (10, 1), (11, 2), (12, 3);
UPDATE tags SET manual_order = true WHERE id = 10;
UPDATE media_tags SET position = 1 WHERE media_id = 1 AND tag_id = 10;

DO $$
DECLARE
    first_id bigint;
    second_id bigint;
    standalone_id bigint;
BEGIN
    first_id := resolve_album_tag('name:other', 'Other', 1);
    second_id := resolve_album_tag('name:other', 'Other', 2);
    standalone_id := resolve_album_tag('name:other', 'Other', NULL);
    IF first_id = second_id OR first_id = standalone_id OR second_id = standalone_id
       OR first_id IS DISTINCT FROM resolve_album_tag('name:other', 'Renamed import', 1)
       OR (SELECT name FROM tags WHERE id = first_id) IS DISTINCT FROM 'Other'
       OR standalone_id IS DISTINCT FROM resolve_album_tag('name:other', 'Other', NULL) THEN
        RAISE EXCEPTION 'Album identity was incorrectly resolved';
    END IF;
    PERFORM attach_media_tag(4, 5, true, true);
    IF (SELECT imported FROM media_tags WHERE media_id = 4 AND tag_id = 5) THEN
        RAISE EXCEPTION 'Manual tag became imported';
    END IF;
    PERFORM attach_media_tag(2, 2, true, true);
    IF (SELECT site_imported FROM media WHERE id = 2) THEN
        RAISE EXCEPTION 'Manual site became imported';
    END IF;
    BEGIN
        PERFORM attach_media_tag(2, 1, true, true);
        RAISE EXCEPTION 'Conflicting site assignment was accepted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO tags (id, namespace, name, tag_key, site_id) VALUES (200, 'album', 'Duplicate', 'name:trip', 1);
        RAISE EXCEPTION 'Duplicate album key in the same site was accepted';
    EXCEPTION WHEN unique_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO tags (id, namespace, name, tag_key) VALUES (201, 'album', 'Duplicate', 'name:trip');
        RAISE EXCEPTION 'Duplicate unscoped album key was accepted';
    EXCEPTION WHEN unique_violation THEN NULL;
    END;
    BEGIN
        UPDATE media SET site_id = 3 WHERE id = 4;
        RAISE EXCEPTION 'A person tag was accepted as a site';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO media_tags (media_id, tag_id, tag_namespace) VALUES (1, 2, 'site');
        RAISE EXCEPTION 'A second site was accepted through media_tags';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO media_tags (media_id, tag_id, tag_namespace) VALUES (4, 2, '');
        RAISE EXCEPTION 'A site tag disguised as a generic tag was accepted';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO media_tags (media_id, tag_id, tag_namespace, album_site_key) VALUES (1, 11, 'album', 2);
        RAISE EXCEPTION 'Cross-site album membership was accepted';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO media_tags (media_id, tag_id, tag_namespace, album_site_key) VALUES (4, 10, 'album', 1);
        RAISE EXCEPTION 'Unscoped media was accepted into a site album without assigning its site';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO media_tags (media_id, tag_id, tag_namespace) VALUES (4, 12, 'album');
        RAISE EXCEPTION 'Album scope key was omitted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO tag_links (owner_tag_id, owner_namespace, tag_id, tag_namespace)
        VALUES (10, 'album', 2, 'site');
        RAISE EXCEPTION 'A second album site relationship was accepted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    BEGIN
        UPDATE media SET site_id = 2 WHERE id = 1;
        RAISE EXCEPTION 'Changing site left invalid album memberships behind';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;

    IF (SELECT array_agg(id ORDER BY id DESC) FROM album_page()) IS DISTINCT FROM ARRAY[12,11,10]::bigint[]
       OR (SELECT sum(media_count) FROM album_page()) IS DISTINCT FROM 3::numeric
       OR (SELECT array_agg(id) FROM album_page(12, 1)) IS DISTINCT FROM ARRAY[11]::bigint[]
       OR (SELECT array_agg(id) FROM album_page(requested_site => 1)) IS DISTINCT FROM ARRAY[10]::bigint[]
       OR (SELECT array_agg(id) FROM album_page(unscoped_only => true)) IS DISTINCT FROM ARRAY[12]::bigint[] THEN
        RAISE EXCEPTION 'Album counts, site scope, or cursor pagination are incorrect';
    END IF;
    IF (SELECT album_count FROM people_page() WHERE id = 3) IS DISTINCT FROM 3::bigint
       OR (SELECT media_count FROM people_page() WHERE id = 3) IS DISTINCT FROM 2::bigint
       OR (SELECT album_count FROM people_page() WHERE id = 4) IS DISTINCT FROM 1::bigint
       OR (SELECT array_agg(id) FROM people_page('ada', 3, 1)) IS DISTINCT FROM ARRAY[4]::bigint[] THEN
        RAISE EXCEPTION 'People counts, independent album labels, or cursor pagination are incorrect';
    END IF;

    -- The unified tag interface still provides intersection filters.
    IF (SELECT array_agg(media_id) FROM (
        SELECT media_id FROM media_tag_assignments WHERE tag_id IN (1, 3, 5)
        GROUP BY media_id HAVING count(*) = 3
    ) matched) IS DISTINCT FROM ARRAY[1]::bigint[]
       OR EXISTS (SELECT 1 FROM media_tag_assignments WHERE media_id = 3 AND tag_namespace = 'site') THEN
        RAISE EXCEPTION 'Media tag intersection or optional site is incorrect';
    END IF;
    IF (SELECT selected_media_id FROM tag_covers WHERE tag_id = 11) IS DISTINCT FROM 2::bigint
       OR (SELECT manual_order FROM tags WHERE id = 11)
       OR EXISTS (SELECT 1 FROM media_tags WHERE tag_id = 11 AND position IS NOT NULL) THEN
        RAISE EXCEPTION 'One album modified another album with the same name';
    END IF;
END $$;

-- Removing site is a deliberate write: update dependent album memberships
-- in the same transaction, rather than silently moving or dropping them.
DELETE FROM media_tags WHERE media_id = 1 AND tag_namespace = 'album';
UPDATE media SET site_id = NULL WHERE id = 1;
INSERT INTO media_tags (media_id, tag_id, tag_namespace, album_site_key) VALUES (1, 12, 'album', 0);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM media_tag_assignments WHERE media_id = 1 AND tag_namespace = 'site')
       OR (SELECT count(*) FROM media_tags WHERE media_id = 1 AND tag_namespace = 'person') <> 2
       OR (SELECT media_count FROM album_page() WHERE id = 12) IS DISTINCT FROM 2::bigint
       OR EXISTS (SELECT 1 FROM album_page() WHERE id = 10) THEN
        RAISE EXCEPTION 'Changing a site did not preserve unrelated tags or update album counts';
    END IF;
END $$;

ROLLBACK;
\echo Catalog v2 schema and query contract passed.
