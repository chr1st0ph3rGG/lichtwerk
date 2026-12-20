# Lua tag scripts

Lichtwerk embeds Lua 5.4. The indexer loads an optional script once per scan attempt, after initial setup has enabled scans. The first hook, `tags_for_media`, can assign tags to photos and videos in any namespace. The normal scan still imports relationships from the library's folder layout.

Set `GALLERY_TAG_SCRIPT` to an absolute path visible to the indexer. Keep it empty to run without a script. In Docker Compose, use an override to mount the script read-only and set `GALLERY_TAG_SCRIPT=/plugins/tags.lua` in the Compose environment file.

```yaml
services:
  indexer:
    volumes:
      - ./tags.lua:/plugins/tags.lua:ro
```

Recreate the indexer after modifying the environment, then start a new scan from **Import**. The script file needs read permission for the container user.

## API version 1

Return a table with `api_version = 1` and a function named `tags_for_media`. The function receives a table containing `path` relative to the media library root, the filename as `name`, and `kind` as `image` or `video`.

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

While a script is enabled, each rescan updates the Lua-owned assignments for each file. An empty list clears those assignments. Existing manual tags and imported person and album relationships are preserved. Assigning a Lua tag manually takes ownership of that assignment from the script. Disabling the script preserves the tags already assigned.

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

An indexed photo supplies its generated preview. For a separate cover file outside the catalog, supply a JPEG of at most 1 MiB. The same image can be used for multiple tags. If a scan declares different images for one tag, Lichtwerk chooses the first path in byte order.

Lichtwerk applies cover changes when the scan completes successfully. A manual cover takes precedence and resetting it reveals the scripted cover. When a later scan omits a cover, the previous scripted cover stays available. A missing or invalid cover file fails the scan and preserves the existing covers.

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

The indexer limits script size, interpreter memory, and instructions. A script error fails the scan before missing-file reconciliation. Completed batches remain in the catalog. Keep rules deterministic and start a fresh scan after changing a script so all files use the same rules.
