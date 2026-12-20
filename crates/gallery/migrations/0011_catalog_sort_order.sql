CREATE INDEX media_filename_order ON media (filename_order, id) WHERE available;
CREATE INDEX media_modified_order ON media (modified_ns, id) WHERE available;
CREATE INDEX videos_name_order ON media (lower(name), id) WHERE available AND kind = 'video';
CREATE INDEX albums_name_order ON tags (lower(name), id) WHERE namespace = 'album';
