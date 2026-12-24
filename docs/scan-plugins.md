# Lua scan plugins

lichtwerk embeds Lua 5.4. The indexer loads scan plugins after initial setup has enabled scans. A plugin's `tags_for_media` hook assigns tags to photos and videos in any namespace. For newly discovered media, lichtwerk also applies built-in folder classification when a namespace has no plugin-generated tag. Person and album fallback is resolved independently for every media file; custom namespaces never suppress folder-based person or album fallback.

## Configure plugins

Place each plugin in a separate Lua file. Put their paths in the `plugins` array of a JSON configuration file in execution order.

```json
{
  "plugins": ["01-people.lua", "02-sidecars.lua", "03-covers.lua"]
}
```

Relative paths are resolved beside the configuration file. Absolute paths are also supported. Set `GALLERY_SCAN_PLUGINS_CONFIG` to the absolute path of this JSON file. For Docker Compose, mount the directory read-only on the indexer and set `GALLERY_SCAN_PLUGINS_CONFIG=/plugins/scan-plugins.json` in the Compose environment file.

```yaml
services:
  indexer:
    volumes:
      - ./plugins:/plugins:ro
```

Recreate the indexer after modifying the environment, then start a scan from the **Media source** button in the sidebar. The indexer reloads the file and scripts for each new scan. Each plugin gets its own Lua state. The configuration supports up to 16 plugins.

Existing installations can keep using `GALLERY_TAG_SCRIPT` for one script. A configured JSON file takes precedence, including an empty `plugins` array, which disables scripting.

## Classification and fallback

Plugins run in their configured order for each newly discovered media path. The `tags` field passed to a plugin contains the unique tags returned by earlier plugins for that media item. lichtwerk collects and deduplicates all valid tags returned by the plugins, then resolves classification for that media file after all plugins have finished. Parsed tag namespaces determine fallback, never raw string prefixes.

- If at least one plugin returns a `person::` tag, all plugin-generated person assignments are used and no folder-derived person is created or assigned for that file. Otherwise the normal folder-based person classification applies when the directory structure provides a person.
- If at least one plugin returns an `album::` tag, all plugin-generated album assignments are used and no folder-derived album is created or assigned for that file. Otherwise the normal folder-based album classification applies when the directory structure provides an album.
- Custom namespaces are always preserved and never suppress person or album fallback.
- An empty plugin result triggers normal built-in classification and still imports the file. A plugin execution error fails the scan; it is never treated as an empty result.
- With no configured plugins, folder-based classification behaves as before.

| Plugin result | Person source | Album source |
| --- | --- | --- |
| No plugins | Built-in | Built-in |
| Empty result | Built-in | Built-in |
| Custom tags only | Built-in | Built-in |
| Person only | Plugin | Built-in |
| Album only | Built-in | Plugin |
| Person and album | Plugin | Plugin |
| Person and custom tags | Plugin | Built-in |
| Album and custom tags | Built-in | Plugin |
| All namespaces | Plugin | Plugin |

Plugin-generated `person::` and `album::` tags are ordinary namespace tags, but they suppress the corresponding folder-derived identity for that file. Named `album::` tags keep their name-based tag identity, while folder-derived album fallback keeps its source-path identity so unrelated folders with the same display name remain separate. Person and album relationships are linked for each resolved file so albums remain available under person profiles and through album filters, including mixed plugin and fallback classifications. Folder-derived people or albums are never created just to satisfy a relationship when plugins already supplied that namespace.

## API version 1

Return a table with `api_version = 1` and a function named `tags_for_media`. The function receives a table containing `path` relative to the media library root, the filename as `name`, `kind` as `image` or `video`, and `tags` as an array of the unique tags returned by earlier plugins for that media item. These tags are strings in the same format as the output. The scanner calls the hook only for media paths that have never been imported. Each plugin receives the accumulated unique tags from earlier plugins. A tag from any plugin is enough to import the file; when all plugins return an empty list the scanner still imports the file using built-in person and album fallback. Each plugin gets its own Lua state.

```lua
return {
    api_version = 1,
    tags_for_media = function(media)
        if media.path:match("^Ada/Trip/") then
            return {"person::Sam", "theme::Travel"}
        end
        if media.kind == "video" then
            return {"format::Video", "Archive"}
        end
        return {}
    end,
}
```

Return a dense array of up to 32 tag entries. A plain name creates a general tag. A name such as `theme::Travel` uses that namespace. Names follow the same validation and case-insensitive lookup as manual tags. Named `album::` tags use the same name-based lookup as manually created album tags. Imported albums keep their separate path-based identities.

A later scan of an imported path refreshes file information and availability, and preserves its catalog entry and tag assignments. Removing a tag in the gallery also works for an imported media assignment. The next scan keeps that removal. This also applies if the contents at that path change or if a previously unavailable file returns. Ordinary scans therefore do not retroactively reclassify previously indexed media.

## Upgrading existing catalogs

The corrected namespace-aware fallback applies to newly discovered media paths. Previously imported media keep their existing catalog entries, assignments, descriptions, and covers on ordinary scans. To apply the current plugin and fallback classification to previously indexed media, run **Import → Rebuild catalog**. A catalog rebuild re-imports every media path with the current rules; it discards manual tags, assignments, descriptions, covers, and gallery ordering, and publishes the replacement atomically. If the rebuild fails, the previous catalog remains intact. No environment variable or configuration change is required to enable namespace-aware fallback.

### Tag descriptions

Return a table with `name` and `description` to set a tag's description. You can include `image` in the same table.

```lua
return {
    api_version = 1,
    tags_for_media = function(media)
        if media.path:match("^Ada/Trip/") then
            return {{
                name = "theme::Travel",
                description = "Photos and videos from trips.",
            }}
        end
        return {}
    end,
}
```

Descriptions can contain up to 4,000 characters, including line breaks. lichtwerk trims surrounding whitespace. An empty string leaves the scripted description unset. A later import preserves an existing scripted description.

When initially setting a description, the last plugin that supplies one for a tag wins. If that plugin supplies multiple descriptions across the scan, lichtwerk chooses the first in byte order. The description becomes visible after a successful scan. A description entered in **Edit tag** takes precedence. Clearing it reveals the scripted description.

### Tag covers

An entry can also be a table with `name` and an optional `image` path. The path is relative to the media library root. Strings still work for tags without a cover.

```lua
return {
    api_version = 1,
    tags_for_media = function(media)
        if media.path == "Ada/Trip/01.jpg" then
            return {{name = "theme::Travel", image = media.path}, "Archive"}
        end
        return {}
    end,
}
```

An indexed photo supplies its generated preview. For a separate cover file outside the catalog, supply a JPEG of at most 1 MiB. The same image can be used for multiple tags. When initially setting a scripted cover, if several plugins declare images for the same tag, the last plugin that supplies an image wins. If that plugin declares multiple paths, lichtwerk chooses the first path in byte order.

lichtwerk publishes a new scripted cover when the scan completes successfully. A manual cover takes precedence and resetting it reveals the scripted cover. A later import preserves the existing scripted cover. A missing or invalid cover file fails the scan and preserves the existing covers.

## Media library access

Use `gallery.fs` to read sidecars, inspect nearby files, or list a folder. Pass paths relative to the media library root with `/` as the separator. Use `"."` for the library root when listing or inspecting it. Absolute paths, parent traversal, and symbolic links in access paths are rejected. The API has no write operations.

| Function | Result |
| --- | --- |
| `gallery.fs.stat(path)` | A table with `kind` set to `"file"` or `"directory"`. Files also report their byte `size`. |
| `gallery.fs.read(path, limit, offset)` | A byte string with up to `limit` bytes starting at the zero-based `offset`. The defaults are 1 MiB and zero. Each call accepts a maximum of 1 MiB. |
| `gallery.fs.list(path)` | A sorted array of UTF-8 entry names. Directories with more than 1024 UTF-8 entries return an error. |

A missing path returns `nil, "not_found"`. Other access errors fail the scan. The script can make up to 32 filesystem calls while loading and up to 32 per media item.

```lua
return {
    api_version = 1,
    tags_for_media = function(media)
        local data = gallery.fs.read(media.path .. ".label", 256)
        local label = data and data:match("^([%w _-]+)")
        return label and {"topic::" .. label} or {}
    end,
}
```

The indexer limits script size, interpreter memory, and instructions. A script error fails the scan before missing-file reconciliation and is never treated as an empty result. Completed batches remain in the catalog. Keep rules deterministic. If plugin contents or order change before an interrupted scan resumes, it fails with a message to start a new scan.


### Site and album identity

A media item may have one Site tag or no Site tag. Returning two different
Site tags for a file is an import error. Album tags are resolved within the
media's Site (or the standalone scope). The same album name at two sites
creates two independent album IDs. Folder-derived fallback albums also follow
this rule. Tagging a photo with a person includes its albums in that person's
gallery without assigning the person tag to the albums themselves.
Existing paths retain their existing assignments until explicitly edited or
the catalog is rebuilt.
