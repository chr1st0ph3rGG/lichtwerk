-- Optional plan/latency measurement, never against a production catalog.
-- psql -X -v ON_ERROR_STOP=1 -v media_rows=2000000 "$DATABASE_URL" -f tests/catalog-v2-scale.sql
\if :{?media_rows}
\else
\set media_rows 2000000
\endif
\timing on
BEGIN;
CREATE SCHEMA catalog_v2_scale;
SET LOCAL search_path TO catalog_v2_scale, public;
\ir ../crates/gallery/catalog-v2/schema.sql
\ir ../crates/gallery/catalog-v2/queries.sql

INSERT INTO tags (id, namespace, name, tag_key)
SELECT n, 'person', 'Person ' || n, 'person:' || n FROM generate_series(1,400) n;
INSERT INTO tags (id, namespace, name, tag_key)
SELECT 10000+n, 'site', 'Site ' || n, 'site:' || n FROM generate_series(1,20) n;
INSERT INTO tags (id, namespace, name, tag_key, site_id)
SELECT 1000+n, 'album', 'Album ' || n, CASE WHEN n % 7 = 0 THEN 'standalone:' || n ELSE 'album:' || ((n-1) / 20) END,
       CASE WHEN n % 7 = 0 THEN NULL ELSE 10001 + ((n-1) % 20) END
FROM generate_series(1,8000) n;

INSERT INTO media (id, path, name, filename_order, kind, size, modified_ns, last_scan, site_id)
SELECT n, n || '.jpg', 'Photo ' || (n % 10000), convert_to(lpad(n::text,10,'0'),'UTF8'),
       CASE WHEN n % 17 = 0 THEN 'video' ELSE 'image' END,
       1500000, n, 1, CASE WHEN n % 5 = 0 THEN NULL ELSE a.site_id END
FROM generate_series(1,:media_rows) n
JOIN tags a ON a.id = 1001 + ((n-1) % 8000);
INSERT INTO media_tags (media_id, tag_id, tag_namespace, album_site_key, imported)
SELECT id, 1001 + ((id-1) % 8000), 'album', site_key, true FROM media WHERE id % 5 <> 0;
INSERT INTO media_tags (media_id, tag_id, tag_namespace, imported)
SELECT id, CASE WHEN id % 7 < 2 THEN 1 ELSE 2 + (id % 399) END, 'person', true FROM media;
INSERT INTO tag_links (owner_tag_id, owner_namespace, tag_id, tag_namespace, imported)
SELECT a.id, 'album', 1 + (a.id % 400), 'person', true FROM tags a WHERE namespace = 'album';
ANALYZE tags;
ANALYZE media;
ANALYZE media_tags;
ANALYZE tag_links;

\echo Default album page
EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM album_page();
\echo Site album page
EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM album_page(requested_site => 10001);
\echo Default people page
EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM people_page();
\echo Next people page
EXPLAIN (ANALYZE, BUFFERS) SELECT * FROM people_page('person 2', 2);
ROLLBACK;
