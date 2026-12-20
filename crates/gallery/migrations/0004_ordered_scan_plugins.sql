ALTER TABLE scans ADD COLUMN lua_revision bytea;
ALTER TABLE scan_lua_covers ADD COLUMN plugin_priority integer NOT NULL DEFAULT 0;
