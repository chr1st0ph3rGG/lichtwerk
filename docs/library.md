# Library organization

lichtwerk indexes the existing directory structure without modifying original media.

## Folder structure

```text
Photos/
├── Person A/
│   ├── Portrait.jpg
│   └── Studio/
│       ├── Photo.jpg
│       └── Extras/
│           └── Clip.mp4
└── Person B/
    └── Video.mp4
```

The first directory level represents people. Each first-level subdirectory within a person's folder is an album; deeper directories remain part of that album. Files directly inside a person's folder appear on that person's profile without an album. Files directly inside a media root appear without a person assignment. Each separate source mount has its own hierarchy.

[Lua scan plugins](scan-plugins.md) can assign tags and override folder-derived person and album classification for newly discovered files. Set `GALLERY_SCAN_PLUGINS_ONLY=true` to let plugins exclusively determine automatic tags without built-in folder-based classification.

## People, albums, sites and tags

Use **People**, **Albums**, **Sites**, **Tags** and **Media** to browse the catalog. Search or combine filters to match all selected tags. Create plain tags such as `Favorites` or group them using namespaces such as `lighting::Window light`.

Use **Assignments** on an album to link people and apply tags. Individual media have independent assignments. People do not need a source folder. A person's albums include directly assigned albums and albums containing media tagged with that person.

Albums have their own identities even when their names match. Each album and media item can belong to one site or no site. Album memberships require matching site scopes; remove incompatible memberships before changing the site. See the [catalog model](catalog-v2.md) for details.

When a file changes at the same path, its manual assignments are retained. Moving a file gives it a new catalog ID. Compatible videos play in the browser; other formats can be downloaded as originals.

## Covers and ordering

Use **Edit tag** to add descriptions and upload thumbnails. To use an existing gallery photo, open its three-dot menu, choose **Set as tag thumbnail** and select an assigned tag. Both options support cropping. Automatic covers prefer filenames ending in `cover`, then `cover-clean`, before the extension.

Use **Sort by** to browse by name or date. Media dates are file modification times; album dates use the latest available photo. People and tags use their catalog insertion dates. Imported albums use number-aware filename order by default. Choose **Reorder media** in a person or tag gallery to customize the order, or **Restore automatic order** to reset it.

## Bulk editing

Choose **Select media**, select individual cards or Shift-click for a range. **Select all loaded** selects the currently loaded items. The selection persists as more pages load. Use **Tag selected media** to add or remove multiple tags. Tags inherited from the source folders stay assigned.
