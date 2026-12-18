CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE INDEX media_name_search ON media USING gin (name gin_trgm_ops) WHERE available;
CREATE INDEX album_name_search ON albums USING gin (name gin_trgm_ops);
