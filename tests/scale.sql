-- Load into a disposable database initialized by the application.
-- Unlogged data avoids measuring WAL volume during fixture creation.
ALTER TABLE media_tags SET UNLOGGED;
ALTER TABLE media_models SET UNLOGGED;
ALTER TABLE previews SET UNLOGGED;
ALTER TABLE cached_previews SET UNLOGGED;
ALTER TABLE media SET UNLOGGED;

INSERT INTO models(id,name) SELECT n, 'Model ' || n FROM generate_series(1,400) n;
INSERT INTO albums(id,path,name,model_id)
SELECT n, 'Benchmark/' || n, 'Album ' || n, 1 + (n % 400)
FROM generate_series(1,8000) n;

DROP INDEX media_name_search;
INSERT INTO media(path,name,kind,model_id,album_id,size,modified_ns,last_scan)
SELECT n::text || '.jpg', 'Photo ' || (n % 10000),
       CASE WHEN n % 17 = 0 THEN 'video' ELSE 'image' END,
       CASE WHEN n % 7 < 2 THEN 1 ELSE 2 + (n % 399) END,
       CASE WHEN n % 5 = 0 THEN NULL ELSE 1 + (n % 8000) END,
       1500000, 0, 1
FROM generate_series(1,2000000) n;
CREATE INDEX media_name_search ON media USING gin (name gin_trgm_ops) WHERE available;

INSERT INTO tags(id,name,normalized) VALUES (1,'Studio','studio'),(2,'Analog','analog'),(3,'Reise','reise');
INSERT INTO media_tags(media_id,tag_id) SELECT id,1 FROM media WHERE id % 5 = 0;
INSERT INTO media_tags(media_id,tag_id) SELECT id,2 FROM media WHERE id % 31 = 0;
INSERT INTO media_tags(media_id,tag_id) SELECT id,3 FROM media WHERE id % 19 = 0;
ANALYZE;
