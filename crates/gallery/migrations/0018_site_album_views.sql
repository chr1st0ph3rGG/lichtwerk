-- Site-scoped logical album state. Covers, manual ordering, and manual
-- positions are keyed by the logical album (site_id, album_id), so two site
-- albums that share an album tag stay independent.
CREATE TABLE site_album_covers (
    site_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    album_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    automatic_media_id bigint REFERENCES media ON DELETE SET NULL,
    selected_media_id bigint REFERENCES media ON DELETE SET NULL,
    image bytea,
    crop jsonb,
    PRIMARY KEY (site_id, album_id)
);

CREATE TABLE site_album_orders (
    site_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    album_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    manual_order boolean NOT NULL DEFAULT false,
    PRIMARY KEY (site_id, album_id)
);

CREATE TABLE site_album_positions (
    site_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    album_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    media_id bigint NOT NULL REFERENCES media ON DELETE CASCADE,
    position bigint NOT NULL,
    PRIMARY KEY (site_id, album_id, media_id)
);
CREATE INDEX site_album_positions_order
    ON site_album_positions (site_id, album_id, position, media_id);
