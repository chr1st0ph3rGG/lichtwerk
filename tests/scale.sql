-- Load into a disposable database initialized by the application.
-- Unlogged data avoids measuring WAL volume during fixture creation.
\if :{?media_rows}
\else
\set media_rows 2000000
\endif
ALTER TABLE media_tags SET UNLOGGED;
ALTER TABLE previews SET UNLOGGED;
ALTER TABLE cached_previews SET UNLOGGED;
ALTER TABLE tag_covers SET UNLOGGED;
ALTER TABLE media SET UNLOGGED;
SET gallery.defer_counters = 'on';

INSERT INTO tags(id,namespace,name,tag_key)
SELECT n,'person','Person ' || n,'name:person ' || n FROM generate_series(1,400) n;
INSERT INTO tags(id,namespace,name,tag_key)
SELECT 10003+n,'site','Site ' || n,'name:site ' || n FROM generate_series(1,20) n;
INSERT INTO tags(id,namespace,name,tag_key,source_person_id,site_id)
SELECT 1000+n,'album','Album ' || n,'name:album ' || n,1 + (n % 400),
       10004 + ((n-1) % 20) FROM generate_series(1,8000) n;

DROP INDEX media_name_search;
INSERT INTO media(path,name,kind,filename_order,person_id,album_id,site_id,size,modified_ns,last_scan)
SELECT n::text || '.jpg', 'Photo ' || (n % 10000),
       CASE WHEN n % 17 = 0 THEN 'video' ELSE 'image' END,
       convert_to(lpad(n::text,10,'0'),'UTF8'),
       CASE WHEN n % 7 < 2 THEN 1 ELSE 2 + (n % 399) END,
       CASE WHEN n % 5 = 0 THEN NULL ELSE 1001 + (n % 8000) END,
       CASE WHEN n % 5 = 0 THEN NULL ELSE 10004 + (n % 20) END,
       1500000, 0, 1
FROM generate_series(1,:media_rows) n;
CREATE INDEX media_name_search ON media USING gin (name gin_trgm_ops) WHERE available;

INSERT INTO media_tags(media_id,tag_id,tag_namespace,imported) SELECT id,person_id,'person',true FROM media;
INSERT INTO media_tags(media_id,tag_id,tag_namespace,album_site_key,imported) SELECT id,album_id,'album',site_key,true FROM media WHERE album_id IS NOT NULL;
INSERT INTO tags(id,namespace,name,tag_key) VALUES
 (10001,'','Studio','name:studio'),(10002,'','Analog','name:analog'),(10003,'','Travel','name:travel');
INSERT INTO media_tags(media_id,tag_id,tag_namespace) SELECT id,10001,'' FROM media WHERE id % 5 = 0;
INSERT INTO media_tags(media_id,tag_id,tag_namespace) SELECT id,10002,'' FROM media WHERE id % 31 = 0;
INSERT INTO media_tags(media_id,tag_id,tag_namespace) SELECT id,10003,'' FROM media WHERE id % 19 = 0;
SELECT setval('tags_id_seq', (SELECT max(id) FROM tags));
RESET gallery.defer_counters;
SELECT refresh_tag_counters(ARRAY(SELECT id FROM tags));
ANALYZE;
