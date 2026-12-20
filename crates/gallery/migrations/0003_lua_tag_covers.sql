ALTER TABLE tag_covers
    ADD COLUMN lua_image bytea,
    ADD COLUMN lua_media_id bigint REFERENCES media ON DELETE SET NULL;

CREATE TABLE scan_lua_covers (
    scan_id bigint NOT NULL REFERENCES scans ON DELETE CASCADE,
    tag_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    path text NOT NULL,
    PRIMARY KEY (scan_id, tag_id)
);
