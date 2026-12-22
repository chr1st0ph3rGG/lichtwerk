# Lua scan plugins

Lichtwerk embeds Lua 5.4. The indexer loads scan plugins after initial setup has enabled scans. A plugin's `tags_for_media` hook assigns tags to photos and videos in any namespace. The normal scan still imports relationships from the library's folder layout.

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

Recreate the indexer after modifying the environment, then start a scan from **Import**. The indexer reloads the file and scripts for each new scan. Each plugin gets its own Lua state. The configuration supports up to 16 plugins.

Existing installations can keep using `GALLERY_TAG_SCRIPT` for one script. A configured JSON file takes precedence, including an empty `plugins` array, which disables scripting.

## API version 1

Return a table with `api_version = 1` and a function named `tags_for_media`. The function receives a table containing `path` relative to the media library root, the filename as `name`, `kind` as `image` or `video`, and `tags` as an array of the unique tags returned by earlier plugins for that media item. These tags are strings in the same format as the output. The scanner combines the plugins' results and assigns each tag once. The scanner calls the hook only for media paths that have never been imported. If all plugins return an empty list for a new path, the scanner leaves it out and checks it again on a later scan. A tag from any plugin is enough to import the file.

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

A later scan of an imported path refreshes file information and availability, and preserves its catalog entry and tag assignments. Removing a tag in the gallery also works for an imported media assignment. The next scan keeps that removal. This also applies if the contents at that path change or if a previously unavailable file returns.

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

Descriptions can contain up to 4,000 characters, including line breaks. Lichtwerk trims surrounding whitespace. An empty string leaves the scripted description unset. A later import preserves an existing scripted description.

When initially setting a description, the last plugin that supplies one for a tag wins. If that plugin supplies multiple descriptions across the scan, Lichtwerk chooses the first in byte order. The description becomes visible after a successful scan. A description entered in **Edit tag** takes precedence. Clearing it reveals the scripted description.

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

An indexed photo supplies its generated preview. For a separate cover file outside the catalog, supply a JPEG of at most 1 MiB. The same image can be used for multiple tags. When initially setting a scripted cover, if several plugins declare images for the same tag, the last plugin that supplies an image wins. If that plugin declares multiple paths, Lichtwerk chooses the first path in byte order.

Lichtwerk publishes a new scripted cover when the scan completes successfully. A manual cover takes precedence and resetting it reveals the scripted cover. A later import preserves the existing scripted cover. A missing or invalid cover file fails the scan and preserves the existing covers.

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

The indexer limits script size, interpreter memory, and instructions. A script error fails the scan before missing-file reconciliation. Completed batches remain in the catalog. Keep rules deterministic. If plugin contents or order change before an interrupted scan resumes, it fails with a message to start a new scan.
