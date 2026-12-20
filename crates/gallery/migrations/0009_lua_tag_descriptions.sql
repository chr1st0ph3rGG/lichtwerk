ALTER TABLE tags ADD COLUMN lua_description text;

CREATE TABLE scan_lua_descriptions (
    scan_id bigint NOT NULL REFERENCES scans ON DELETE CASCADE,
    tag_id bigint NOT NULL REFERENCES tags ON DELETE CASCADE,
    description text NOT NULL,
    plugin_priority integer NOT NULL,
    PRIMARY KEY (scan_id, tag_id)
);
