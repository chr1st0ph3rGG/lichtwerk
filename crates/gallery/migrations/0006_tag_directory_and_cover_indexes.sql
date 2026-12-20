CREATE INDEX tags_directory_order ON tags (name, id);
CREATE INDEX tags_namespace_directory_order ON tags (namespace, name, id);

CREATE FUNCTION cover_priority(filename text) RETURNS integer
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE
        WHEN filename COLLATE "C" ~* 'cover[.][^.]+$' THEN 2
        WHEN filename COLLATE "C" ~* 'cover-clean[.][^.]+$' THEN 1
        ELSE 0
    END
$$;

CREATE INDEX media_named_covers ON media (cover_priority(name) DESC, id DESC)
WHERE available AND kind = 'image' AND cover_priority(name) > 0;
