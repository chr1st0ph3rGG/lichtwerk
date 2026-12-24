# Deployment and operations

Start with the [README quick start](../README.md#quick-start). The [Compose file](../compose.yaml) runs PostgreSQL and three application roles: web, indexer and preview worker. The public image requires no registry credentials. The originals are mounted read-only at `/media/originals`; generated previews use a Docker-managed volume at `/var/cache/gallery`.

Keep application configuration and credentials in [`.env`](../.env.example), and Docker settings such as images, users, published ports and host paths in `compose.yaml`. The default web port is 3000. You can also manage the stack through Dockge.

## Authentication and reverse proxies

The default configuration is for a private network. Set `GALLERY_ADMIN_PASSWORD` to require login. Behind an HTTPS reverse proxy, set `GALLERY_SECURE_COOKIE=true` and configure `GALLERY_TRUSTED_PROXIES` with the proxy's IP address or CIDR range so login throttling uses the forwarded client address.

Login throttling allows five failed attempts per client in 15 minutes before returning HTTP 429 with a `Retry-After` header. Restarting the web service clears sessions; restart it after changing the admin password.

## Media sources

For multiple media directories, give each mount a separate target directly below `/media/originals`. For example, replace the original mount anchor with:

```yaml
x-originals: &originals
  type: bind
  source: /m1
  target: /media/originals/m1
  read_only: true
  bind:
    create_host_path: false

x-originals-m2: &originals-m2
  <<: *originals
  source: /m2
  target: /media/originals/m2
```

Add `- *originals-m2` after `- *originals` in the volume lists of web, indexer and worker. Keep the existing preview cache mounts. Keep internal mount paths stable: they form part of media and album paths, so changing them can invalidate catalog identities and manual assignments. Adding a mount to an existing set of named mounts preserves existing IDs.

## Scans

Confirm the first scan under **Initial setup**. Start later scans from **Media source** or set `GALLERY_SCAN_SECONDS` (default: 21600 seconds). A value of zero disables scheduled scans, not the initial scan.

Hidden entries, `lost+found` and `@eaDir` are skipped. Use `GALLERY_SCAN_EXCLUDES` for additional directory names. Unreadable or disappearing subtrees are reported and excluded from missing-file reconciliation for that scan.

If a media directory disappears or its recorded filesystem identity changes, the scanner stops before marking its media missing. Check the source before scanning again. If containers still see a stale mount after a storage outage, recreate them. Existing catalog entries and cached previews remain available. On a catalog without recorded source identities, a successful scan with the existing media directories mounted is needed to enable original file serving.

Ordinary scans preserve manual assignments. **Rebuild catalog** reimports everything with the current folder and [Lua scan rules](scan-plugins.md). A successful rebuild discards manual tags, assignments, descriptions, covers and gallery ordering. Original files, login and settings are kept. Confirm by typing `REBUILD`. The previous catalog remains available until an atomic replacement succeeds; a failed rebuild retains it.

By default, folder structure classifies new media into people and albums when plugins do not supply those namespaces. Set `GALLERY_SCAN_PLUGINS_ONLY=true` to disable all built-in folder-based person and album classification, including fallback, and let [Lua scan plugins](scan-plugins.md#plugin-only-import-mode) exclusively determine automatic tag assignments. Empty plugin results and imports without configured plugins then index media as unassigned. The setting applies to initial imports, scheduled scans, manual scans, and catalog rebuilds; `false` keeps the default behavior.

## Preview settings

Under **Media source → Preview encoding**, choose the output format and quality for grid thumbnails and large photo previews separately.

| Output | Formats | Default |
| --- | --- | --- |
| Grid thumbnails | WebP, AVIF, JPEG | WebP, quality 85 |
| Large photo previews | WebP, AVIF | WebP, quality 92 |

The corresponding `GALLERY_PREVIEW_*` environment variables override and disable individual UI controls. Use the same page to monitor generation progress, retry failed jobs or clear either preview group.

- `GALLERY_WORKERS`: concurrent preview jobs (default: 2).
- `GALLERY_CACHE_MIB`: LRU disk cache limit for large photo previews and video hover frames (default: 20480 MiB). Persistent grid thumbnails are outside this limit.
- Grid thumbnails and initial video frames persist across restarts. Changed encodings regenerate in the background; existing thumbnails remain available during replacement. Large photo previews are generated on demand or warmed while an album is open.

## Backups and updates

> [!WARNING]
> There are no versioned releases yet. Every update may break any part of the application, including database schemas, configuration and catalog data. There is no supported upgrade or rollback path. A fresh database, reinstall or reimport may be necessary. Do not enable unattended updates.

Back up the original media separately. Back up PostgreSQL to retain the catalog, including manual assignments and uploaded thumbnails:

```bash
docker compose exec -T db pg_dump -U gallery -Fc gallery > gallery.dump
```

Keep a copy of the current Compose file, environment file, and image digest. A database backup is not a guarantee of compatibility with a newer build.

The `latest` image tracks successful builds of `main`. Review changes to the code, configuration and database before updating; test against an isolated copy of the catalog when possible. To explicitly pull a newer build:

```bash
docker compose pull
docker compose up -d
```

These commands replace containers; they do not ensure a successful catalog upgrade. Pin `x-app.image` to a known image digest to avoid pulling a different build unexpectedly. When adopting a newer example Compose file, verify the media and database mount paths and environment settings.

### Known historical breaking changes

- The consolidated database baseline is incompatible with the previous 19-migration history. It requires an empty database directory, a fresh preview cache and a new import. See [catalog v2](catalog-v2.md). Never delete the original media directory.
- The previous Docker Hub image (`chr1st0ph3rgg/lichtwerk:latest`) is no longer updated. The current image is on GHCR. Changing the image name alone does not guarantee catalog compatibility.
- The current PostgreSQL image uses version 17 on Alpine. Moving a catalog initialized with the Debian-based image requires a dump and restore into a fresh Alpine database directory because of locale differences.
- The preview cache is now a named volume rather than a bind mount. Use the current `x-cache` and top-level `volumes` definitions to regenerate previews; retry failed jobs after recreating containers if necessary.

These notes describe known changes, not a comprehensive or supported upgrade procedure.
