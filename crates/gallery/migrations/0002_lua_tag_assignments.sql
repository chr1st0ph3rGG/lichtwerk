ALTER TABLE media_tags ADD COLUMN lua_managed boolean NOT NULL DEFAULT false;
ALTER TABLE media_tags ADD CONSTRAINT lua_tags_are_imported CHECK (NOT lua_managed OR imported);
