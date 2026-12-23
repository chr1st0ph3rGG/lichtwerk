-- Cache per-site album memberships derived from media tags so the Sites
-- directory and detail queries do not rescan every tagged media item.
-- Explicit album-level site assignments stay on tag_links and are combined
-- with these counts at query time.
CREATE TABLE site_album_counts (
    site_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    album_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    media_count bigint NOT NULL CHECK (media_count >= 0),
    PRIMARY KEY (site_id, album_id)
);
CREATE INDEX site_album_counts_album ON site_album_counts (album_id, site_id);

INSERT INTO site_album_counts (site_id, album_id, media_count)
SELECT site_tag.id, album_tag.id, count(*)
FROM tags site_tag
JOIN media_tags site ON site.tag_id = site_tag.id
JOIN media ON media.id = site.media_id AND media.available AND media.kind = 'image'
JOIN media_tags album ON album.media_id = media.id
JOIN tags album_tag ON album_tag.id = album.tag_id AND album_tag.namespace = 'album'
WHERE site_tag.namespace = 'site'
GROUP BY site_tag.id, album_tag.id;

CREATE FUNCTION site_album_counts_insert() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  -- A new site tag pairs with every album tag on the same media, and a new
  -- album tag pairs with every site tag. The two branches overlap when one
  -- statement inserts both, so UNION keeps each media pair counted once.
  WITH pairs AS (
    SELECT added.media_id, added.tag_id AS site_id, album.tag_id AS album_id
    FROM new_rows added
    JOIN tags site_tag ON site_tag.id = added.tag_id AND site_tag.namespace = 'site'
    JOIN media_tags album ON album.media_id = added.media_id
    JOIN tags album_tag ON album_tag.id = album.tag_id AND album_tag.namespace = 'album'
    UNION
    SELECT added.media_id, site.tag_id, added.tag_id
    FROM new_rows added
    JOIN tags album_tag ON album_tag.id = added.tag_id AND album_tag.namespace = 'album'
    JOIN media_tags site ON site.media_id = added.media_id
    JOIN tags site_tag ON site_tag.id = site.tag_id AND site_tag.namespace = 'site'
  )
  INSERT INTO site_album_counts (site_id, album_id, media_count)
  SELECT pair.site_id, pair.album_id, count(*)::bigint
  FROM pairs pair
  JOIN media ON media.id = pair.media_id AND media.available AND media.kind = 'image'
  WHERE true
  GROUP BY pair.site_id, pair.album_id
  ON CONFLICT (site_id, album_id) DO UPDATE
  SET media_count = site_album_counts.media_count + excluded.media_count;
  RETURN NULL;
END $$;

CREATE FUNCTION site_album_counts_delete() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  -- Pair removed rows with every tag the media held before this statement,
  -- including rows deleted in the same statement.
  WITH affected AS (
    SELECT DISTINCT media_id FROM old_rows
  ), before_tags AS (
    SELECT media.media_id, media.tag_id
    FROM media_tags media JOIN affected ON affected.media_id = media.media_id
    UNION
    SELECT removed.media_id, removed.tag_id FROM old_rows removed
  ), pairs AS (
    SELECT removed.media_id, removed.tag_id AS site_id, album.tag_id AS album_id
    FROM old_rows removed
    JOIN tags site_tag ON site_tag.id = removed.tag_id AND site_tag.namespace = 'site'
    JOIN before_tags album ON album.media_id = removed.media_id
    JOIN tags album_tag ON album_tag.id = album.tag_id AND album_tag.namespace = 'album'
    UNION
    SELECT removed.media_id, site.tag_id, removed.tag_id
    FROM old_rows removed
    JOIN tags album_tag ON album_tag.id = removed.tag_id AND album_tag.namespace = 'album'
    JOIN before_tags site ON site.media_id = removed.media_id
    JOIN tags site_tag ON site_tag.id = site.tag_id AND site_tag.namespace = 'site'
  ), deltas AS (
    SELECT pair.site_id, pair.album_id, count(*)::bigint AS delta
    FROM pairs pair
    JOIN media ON media.id = pair.media_id AND media.available AND media.kind = 'image'
    WHERE true
    GROUP BY pair.site_id, pair.album_id
  )
  UPDATE site_album_counts count
  SET media_count = count.media_count - deltas.delta
  FROM deltas
  WHERE count.site_id = deltas.site_id AND count.album_id = deltas.album_id;
  RETURN NULL;
END $$;

CREATE FUNCTION site_album_counts_media_update() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
  was_eligible boolean := OLD.available AND OLD.kind = 'image';
  now_eligible boolean := NEW.available AND NEW.kind = 'image';
BEGIN
  IF was_eligible = now_eligible THEN
    RETURN NULL;
  END IF;
  IF now_eligible THEN
    WITH pairs AS (
      SELECT DISTINCT site_tag.id AS site_id, album_tag.id AS album_id
      FROM media_tags site
      JOIN tags site_tag ON site_tag.id = site.tag_id AND site_tag.namespace = 'site'
      JOIN media_tags album ON album.media_id = site.media_id
      JOIN tags album_tag ON album_tag.id = album.tag_id AND album_tag.namespace = 'album'
      WHERE site.media_id = NEW.id
    )
    INSERT INTO site_album_counts (site_id, album_id, media_count)
    SELECT site_id, album_id, 1 FROM pairs
    ON CONFLICT (site_id, album_id) DO UPDATE
    SET media_count = site_album_counts.media_count + 1;
  ELSE
    WITH pairs AS (
      SELECT DISTINCT site_tag.id AS site_id, album_tag.id AS album_id
      FROM media_tags site
      JOIN tags site_tag ON site_tag.id = site.tag_id AND site_tag.namespace = 'site'
      JOIN media_tags album ON album.media_id = site.media_id
      JOIN tags album_tag ON album_tag.id = album.tag_id AND album_tag.namespace = 'album'
      WHERE site.media_id = NEW.id
    )
    UPDATE site_album_counts count
    SET media_count = count.media_count - 1
    FROM pairs
    WHERE count.site_id = pairs.site_id AND count.album_id = pairs.album_id;
  END IF;
  RETURN NULL;
END $$;

CREATE TRIGGER site_album_counts_insert AFTER INSERT ON media_tags
  REFERENCING NEW TABLE AS new_rows FOR EACH STATEMENT
  EXECUTE FUNCTION site_album_counts_insert();
CREATE TRIGGER site_album_counts_delete AFTER DELETE ON media_tags
  REFERENCING OLD TABLE AS old_rows FOR EACH STATEMENT
  EXECUTE FUNCTION site_album_counts_delete();
CREATE TRIGGER site_album_counts_media_update AFTER UPDATE OF available, kind ON media
  FOR EACH ROW WHEN (OLD.available IS DISTINCT FROM NEW.available OR OLD.kind IS DISTINCT FROM NEW.kind)
  EXECUTE FUNCTION site_album_counts_media_update();
