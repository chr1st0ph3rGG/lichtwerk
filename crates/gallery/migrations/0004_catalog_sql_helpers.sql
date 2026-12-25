-- Reinstalled after a catalog rebuild swaps staging tables into public.
CREATE FUNCTION install_catalog_views() RETURNS void
LANGUAGE plpgsql
AS $$
BEGIN
    EXECUTE $view$
        CREATE OR REPLACE VIEW public.media_tag_assignments AS
        SELECT media_id,tag_id,tag_namespace,imported,lua_managed,position FROM public.media_tags
        UNION ALL SELECT id,site_id,'site'::text,site_imported,site_lua_managed,site_position
        FROM public.media WHERE site_id IS NOT NULL
    $view$;
    EXECUTE $view$
        CREATE OR REPLACE VIEW public.tag_assignments AS
        SELECT owner_tag_id,tag_id,imported FROM public.tag_links
        UNION ALL SELECT id,site_id,false FROM public.tags
        WHERE namespace='album' AND site_id IS NOT NULL
    $view$;
END
$$;

-- Scan-local Lua metadata keeps the source with the higher plugin priority;
-- equal priorities prefer the lexicographically smaller text.
CREATE FUNCTION scan_lua_source_wins(
    candidate_priority integer,
    candidate_text text,
    stored_priority integer,
    stored_text text
) RETURNS boolean
LANGUAGE sql
IMMUTABLE PARALLEL SAFE
AS $$
    SELECT candidate_priority > stored_priority
        OR (candidate_priority = stored_priority
            AND candidate_text COLLATE "C" < stored_text COLLATE "C")
$$;

SELECT install_catalog_views();
