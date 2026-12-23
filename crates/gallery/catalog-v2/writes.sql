-- Reference write operations. Resolve a site's tag before creating albums
-- and attaching album memberships. Repeated import preserves existing labels.

CREATE FUNCTION resolve_album_tag(album_key text, album_name text, album_site bigint DEFAULT NULL)
RETURNS bigint
LANGUAGE sql VOLATILE AS $$
    INSERT INTO tags (namespace, tag_key, name, site_id)
    VALUES ('album', album_key, album_name, album_site)
    ON CONFLICT (namespace, site_id, tag_key) DO UPDATE SET tag_key = excluded.tag_key
    RETURNING id;
$$;

CREATE FUNCTION attach_media_tag(
    target_media bigint, target_tag bigint,
    is_imported boolean DEFAULT false, is_lua_managed boolean DEFAULT false
) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    label tags%ROWTYPE;
    current_site bigint;
BEGIN
    SELECT * INTO STRICT label FROM tags WHERE id = target_tag;
    IF label.namespace = 'site' THEN
        SELECT site_id INTO STRICT current_site
        FROM media WHERE id = target_media FOR UPDATE;
        IF current_site IS NULL THEN
            UPDATE media SET site_id = label.id,
                             site_imported = is_imported,
                             site_lua_managed = is_lua_managed
            WHERE id = target_media;
        ELSIF current_site <> label.id THEN
            RAISE EXCEPTION 'Media already has a site; move its album memberships explicitly'
                USING ERRCODE = 'check_violation';
        END IF;
        -- The same manually assigned Site must not become imported on rescan.
    ELSE
        INSERT INTO media_tags (media_id, tag_id, tag_namespace, album_site_key, imported, lua_managed)
        VALUES (target_media, target_tag, label.namespace,
                CASE WHEN label.namespace = 'album' THEN label.site_key END,
                is_imported, is_lua_managed)
        ON CONFLICT (media_id, tag_id) DO NOTHING;
    END IF;
END;
$$;
