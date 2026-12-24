<h1 align="center">Lichtwerk</h1>

<p align="center">
  <img src="web/public/mark.svg" alt="Lichtwerk logo" width="240" height="240" />
</p>

<p align="center">
  <a href="https://github.com/lichtwerk-gallery/lichtwerk/actions/workflows/publish.yml?query=branch%3Amain"><img src="https://github.com/lichtwerk-gallery/lichtwerk/actions/workflows/publish.yml/badge.svg?branch=main&amp;event=push" alt="Validation and publishing status on main" /></a>
  <a href="https://codecov.io/gh/lichtwerk-gallery/lichtwerk"><img src="https://codecov.io/gh/lichtwerk-gallery/lichtwerk/branch/main/graph/badge.svg" alt="Codecov coverage on main" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--only-blue" alt="License: AGPL-3.0-only" /></a>
  <a href="https://github.com/lichtwerk-gallery/lichtwerk/pkgs/container/lichtwerk"><img src="https://img.shields.io/badge/container-GHCR-blue?logo=github" alt="GitHub Container Registry" /></a>
  <a href="https://github.com/lichtwerk-gallery/lichtwerk"><img src="https://badgen.net/github/stars/lichtwerk-gallery/lichtwerk" alt="GitHub stars" /></a>
</p>

Lichtwerk is a self-hosted gallery for photos and videos in an existing media library. It uses Rust for the API, scanner, and preview worker, Svelte for the browser interface, and PostgreSQL for the catalog and job queue. The Rust web service serves the compiled Svelte files. Docker Compose runs the services using the published Docker image.

[GitHub repository](https://github.com/lichtwerk-gallery/lichtwerk)

## Deploy with Docker Compose

Compose pulls `ghcr.io/lichtwerk-gallery/lichtwerk:latest` for the web service, indexer, and preview worker. The image is published for Linux AMD64 and ARM64. [GitHub Container Registry](https://github.com/lichtwerk-gallery/lichtwerk/pkgs/container/lichtwerk).

1. Download [`compose.yaml`](compose.yaml) and [`.env.example`](.env.example) into the same directory on the Docker host.
2. Copy `.env.example` to `.env` and set `GALLERY_DB_PASSWORD`. Set `GALLERY_ADMIN_PASSWORD` if you want a login. Leave it empty for direct access on your private network. Use `.env` for application settings and credentials. Configure Docker images, ports, users, and host paths in `compose.yaml`.
3. Set `x-originals.source` to your media directory and the database volume's `source` to your PostgreSQL data directory. The account in `x-app.user` needs read access to the media directory. Docker creates and initializes the `previews` volume, and PostgreSQL manages its data directory permissions.
4. Run `docker compose up -d` from that directory. Open the configured port on the Docker host, normally `3000`, and sign in if you set an admin password.

Compose mounts the media directory read-only at `/media/originals` and the `previews` volume at `/var/cache/gallery`. Change the host port under `services.web.ports` if needed.

You can optionally manage the Compose stack through Dockge using the same `compose.yaml` and `.env`.

The public GHCR image can be pulled anonymously; a GitHub account or token is not required.

With password protection, Lichtwerk allows five failed sign-in attempts per client within 15 minutes before responding with HTTP 429 and a `Retry-After` header. One client cannot block other clients from signing in. Clients are identified by their connecting address; behind an HTTPS reverse proxy, set `GALLERY_TRUSTED_PROXIES` to the proxy's address or CIDR range so Lichtwerk uses the forwarded client address instead. All responses include a Content-Security-Policy and related security headers; setting `GALLERY_SECURE_COOKIE=true` also adds HTTP Strict Transport Security.

When you open a new catalog, check the media source under **Initial setup** and choose **Start first scan**. The first scan runs after confirmation, including when `GALLERY_SCAN_SECONDS=0`. After setup, start additional scans from the **Media source** button in the sidebar or use the configured interval. Set the interval to zero to disable scheduled scans. With password protection and an HTTPS reverse proxy, set `GALLERY_SECURE_COOKIE=true`. The default configuration is for a private network. Restarting the web service clears stored sessions and requires signing in again, so restart it after changing `GALLERY_ADMIN_PASSWORD` to end existing sessions.

Lichtwerk records each media directory's filesystem and directory identity in the catalog. If a directory disappears or its identity changes, the scan stops before marking any existing media missing. If the host remounts network storage after an outage, recreate the gallery containers if they still see the previous mount. Some storage systems can change the identity they report after a remount. A reported identity change requires checking the mount. After upgrading an existing catalog, run a scan with the existing media directories mounted. The first successful scan records their identities and enables original file serving.

Scans skip hidden entries and common system folders such as `lost+found` and `@eaDir`. Add more directory names with `GALLERY_SCAN_EXCLUDES`. Unreadable folders and entries that disappear during a scan are skipped, reported on the Import page and in the scan log, and only their subtree is held out of missing-file reconciliation for that scan. Directories without media do not create person or album tags. Rename a tag through `POST /api/tags/{id}` with a `name` field, or delete it with `DELETE /api/tags/{id}`.

Optional Lua plugins can assign tags during scans. Plugins run in their configured order and receive the unique tags returned by earlier plugins. For each newly discovered file, Lichtwerk resolves person and album fallback independently: if any plugin returns a person tag, all plugin-generated person tags are used and no folder-derived person is created or assigned; otherwise folder-based person classification applies. The same rule applies independently to album tags. Custom namespaces never suppress folder-derived person or album fallback, and an empty plugin result falls back to normal folder classification and still imports the file. Without plugins, folder-based classification is unchanged. Existing catalog entries keep their assignments on ordinary scans; use **Rebuild catalog** to apply the current rules to previously indexed media. See [Lua scan plugins](docs/scan-plugins.md) for configuration and the API.

Use **Rebuild catalog** on the media source page for a fresh import of the entire media library with the current Lua rules, including the current fallback rules for previously indexed media. Review the warning, select **Continue to confirmation**, then type `REBUILD` and submit. A successful rebuild replaces every catalog entry and discards manual tags, assignments, descriptions, covers, and gallery ordering. Original files, login, and settings are kept. The previous catalog stays available while the rebuild scans, and the replacement is published atomically. If the rebuild fails, Lichtwerk keeps the previous catalog. **Start scan** continues to preserve existing catalog edits.

### Mount multiple media directories

Give each media directory a separate target directly below `/media/originals`. Replace the `x-originals` section with one anchor per mount, using the same anchors in the `volumes` lists of `web`, `indexer`, and `worker`. Keep their existing cache mounts.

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

Add `- *originals-m2` after `- *originals` for each of the three services. Lichtwerk discovers these mounts automatically and starts the folder hierarchy inside each one. Keep the target names stable because they form part of media and album paths. For an existing catalog, retain its current internal layout to keep its media IDs and manual assignments. Adding another mount to an existing set of named mounts preserves those IDs.

### Update

**Database baseline reset:** The consolidated `0001_init.sql` requires a new PostgreSQL database when upgrading from the former 19-migration history. Stop the stack, back up the old catalog if needed, configure an empty database bind-mount directory and a fresh preview cache, then start the stack and import the library again. Do not remove or modify the original media directory. See [catalog upgrade notes](docs/catalog-v2.md).

When adopting a newer example Compose file for an existing installation, carry over the media and PostgreSQL bind mount sources from your current file. PostgreSQL uses the directory specified by the database mount for its catalog.

```bash
docker compose pull
docker compose up -d
```

If your Compose file still bind-mounts the preview cache, copy the `x-cache` and top-level `volumes` sections from the current example to switch to the Docker-managed cache. Lichtwerk regenerates previews as needed. If jobs already failed, use **Media source → Preview failures → Retry** once after recreating the containers.

Docker Hub images are no longer updated. If your existing Compose file still uses `chr1st0ph3rgg/lichtwerk:latest`, change only `x-app.image` to `ghcr.io/lichtwerk-gallery/lichtwerk:latest`. Keep your database and media bind mounts, environment file, and Compose project name unchanged. Set `x-app.image` in `compose.yaml` to an exact version or digest to control which image Compose pulls. GitHub Actions publishes `latest` after CI passes on `main`. Version tags such as `v0.1.0` publish images tagged `0.1.0`.

## Organize your library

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

The first directory level represents people. Each first-level subdirectory within a person's folder is an album. Photos in deeper subdirectories belong to that album. Photos and videos directly within a person's folder appear on that person's profile. Photos and videos directly in a media root appear in the gallery without a person assignment. This also applies to files directly inside each separate media mount.

Each album has its own globally unique tag ID and may belong to one Site or no Site. Media may also belong to one Site or no Site, and an album membership requires matching scopes. Equal album names at different sites represent independent albums, including their cover and ordering state. A person's albums include those containing photos tagged with that person, as well as directly assigned albums. Neither relationship hides the album's other photos.

Open **Assignments** on an album to link people and apply tags. Individual media have independent assignments and tags. You can add someone even if they have no corresponding source folder.

Changing a Site requires removing incompatible album memberships first. See the [catalog model and upgrade notes](docs/catalog-v2.md). Manual assignments are retained when a file changes at the same path. Moving a file to a new path gives it a new catalog ID. Selecting multiple tags matches items with all of them. Catalog data and existing previews remain available while the source is unavailable. Compatible videos play in the browser. Other formats can be downloaded as originals.

## Browse and edit tags

Use plain names such as `Favorites` or group them with a namespace such as `lighting::Window light`. Browse or search all groups on **Tags**, including imported people and albums, or use the dedicated **People**, **Sites**, and **Albums** pages. The **Sites** view reads the existing `site::` namespace: its overview shows representative covers and distinct site-album counts, and its detail view lists associated site albums as cards. Site membership is stored directly on each album and media item. Filter the People directory by the first letter of a name with the alphabet bar. Album cards show a photo icon and the number of available photos in that album. Photo cards use the same card layout with a photo icon and no count. Albums without photos are hidden from the Albums view. People cards show album, video, and photo counts. Those counts and album card photo counts are stored in the catalog and maintained when assignments, availability or scans change. Videos appear as individual cards in gallery views, including videos stored inside album folders, and show their runtime when duration metadata is available. Imported albums with the same name retain separate identities, and hovering over their titles reveals the source paths.

Every album opens at `/albums/<album>` using its concrete catalog id, including from person profiles, the Albums view, site details, search, and tag listings. Album media, tags, previews, covers, and manual ordering are requested by that album id; an album's site membership is stored on the album itself, so requests do not carry a separate site parameter. Existing `/sites/<site>/albums/<album>` and `/people/<person>/albums/<album>` links redirect to the canonical `/albums/<album>` route. Selecting a `site::` tag in a filter keeps generic tag filtering, while clicking a site tag elsewhere opens its Sites detail view. Browser back and forward restore routes, scroll positions, filters, and loaded pages for the session; the sidebar navigation covers Media, Albums, People, Sites, and Tags, with the media source status button below it and an open album detail marking Albums.

Open **Edit tag** to add a description or upload a thumbnail. To use a photo from the gallery, open the photo and its three-dot menu, choose **Set as tag thumbnail**, and pick an assigned tag. Both options support cropping. Automatic thumbnails prefer assigned photos whose filenames end in `cover`, then `cover-clean`, before the file extension. With no matches, Lichtwerk picks an eligible photo and keeps it while it remains eligible. The saved cover is read directly; successful scans and media tag assignments promote newly eligible named covers without repeating the search on every image request. Uploaded thumbnails are included in PostgreSQL backups.

Use **Sort by** to browse by name or date in either direction. Media dates are file modification times. An album uses its most recently modified available photo. People and tags sort by the order they were added to the catalog. Imported albums use number-aware filename order by default. Tag filters keep that order. Use **Reorder media** in a person or tag gallery to move items within that gallery, then **Restore automatic order** to clear the manual order.

Use **Select media** to tag several photos or videos at once. Click individual cards, Shift-click to select a range, or use **Select all loaded**. The selection stays active when you load another page. With **Tag selected media**, you can add or remove multiple tags in one action. Tags inherited from the source folders stay assigned.

## Operate the stack

- `GALLERY_WORKERS` controls concurrent preview jobs. The default is two CPU workers.
- Video cards show the first still by default. Hover over the thumbnail to cycle through three stills for two seconds each. Move the pointer away to reset to the first still. Lichtwerk samples at 30 seconds, halfway through, and 30 seconds from the end. Videos up to a minute long use the 25%, 50%, and 75% points.
- **Media source → Preview encoding** lets you choose format and quality separately for grid thumbnails and large photo previews. Grid thumbnails support WebP, AVIF, and JPEG. Large photo previews support WebP and AVIF. Set `GALLERY_PREVIEW_GRID_FORMAT`, `GALLERY_PREVIEW_GRID_QUALITY`, `GALLERY_PREVIEW_LARGE_FORMAT`, or `GALLERY_PREVIEW_LARGE_QUALITY` to override individual options. Options controlled by an environment variable are disabled with a note naming the variable. **Reset to defaults** restores WebP with quality 85 for grid thumbnails and WebP with quality 92 for large photo previews. Existing customized settings and environment overrides are kept.
- The same page shows separate generation progress for grid thumbnails and large photo previews, including generated, missing, queued, and failed counts and completion percentages. Only previews matching the current media version and encoding count as generated; outdated or evicted previews stay missing until replaced. Large previews generated on demand count as missing rather than active until they are opened or warmed for an album. Progress refreshes while the import page is visible and stops polling when you leave it or hide the tab.
- The same settings show disk use for persistent thumbnails and large photo previews in binary units with a finer accompanying value, for example `12.483 GiB (12,782.59 MiB) used`. Use **Clear thumbnails** or **Clear previews** to queue removal for that group. The worker regenerates grid thumbnails and video stills in the background. While an album is open, the worker prepares large photo previews for its photos in the background; other large photo previews regenerate when opened.
- Recently viewed thumbnails, covers, and previews are reused in browser memory across scrolling and navigation (up to 512 entries or 64 MiB, retained for five minutes for reuse). The memory cache is cleared on sign-out, completed scans, and preview settings or cache changes. Current image responses support private HTTP revalidation; pending and outdated encodings are not cached for reuse.
- Photo thumbnails and initial video frames stay on the preview volume across restarts. After an encoding change, the worker replaces saved thumbnails in the background. Existing thumbnails are available until their replacements are ready.
- `GALLERY_CACHE_MIB` limits the cache for large photo previews and video hover frames in MiB. The worker evicts the least recently used files in that cache. Persistent grid thumbnails use space on the same volume outside that budget.
- Back up PostgreSQL regularly, for example with `docker compose exec -T db pg_dump -U gallery -Fc gallery > gallery.dump`. This backup includes manually maintained tags and person assignments.
- The Compose stack uses PostgreSQL 17 on Alpine. When moving a catalog initialized with the Debian-based image, dump it and restore it into a fresh Alpine database directory to account for locale differences.
- Scan performance, suitable worker counts, and cache requirements depend on the files, storage, and network. Run `tests/scale.sql` only against a disposable database.

## Verify the application

See the [development harness guide](docs/development-harness.md) for a reproducible local or CI run, browser checks, and the scale profile.

Run `sh tests/fixture.sh /path/to/new-fixture` to generate three sample media files. Start an isolated instance with that source and a fresh database. Use `TEST_URL` and `TEST_PASSWORD` to configure the base URL and password for `python tests/smoke.py`. For a native test instance, set `TEST_FIXTURE` to run the replacement-directory, recovery, and preview invalidation checks against the disposable fixture.

The historical baseline below used two million entries, 400 people, and 8,000 albums before the unified tag schema. Results were recorded over 24 sequential requests per filter with PostgreSQL 17 on a test environment with two CPU cores and 8 GiB of memory. The scale profile in the harness measures the current schema.

| Query | Median | p95 |
| --- | ---: | ---: |
| Unfiltered media | 4.7 ms | 10.7 ms |
| Common person | 6.1 ms | 39.7 ms |
| Two tags | 4.8 ms | 6.5 ms |
| Person and two tags | 9.4 ms | 32.7 ms |
| Filename search | 37.8 ms | 49.4 ms |

## Project layout

| Path | Responsibility |
| --- | --- |
| `crates/gallery/src/catalog/` | Queries, filters, and assignments |
| `crates/gallery/src/scan.rs` | Media scans, recovery, and file reconciliation |
| `crates/gallery/src/media.rs` | Preview jobs, FFmpeg, libvips, and cache |
| `crates/gallery/src/http.rs` | Authentication, HTTP API, and original-file streaming |
| `web/src/` | Svelte gallery and editing interface |
| `web/src/locales/en.js` | English UI messages, including accessibility labels and API error translations |
| `tests/` | API, browser, and catalog benchmark checks |

## License

Lichtwerk is licensed under the [GNU Affero General Public License, version 3](LICENSE) (AGPL-3.0-only).
