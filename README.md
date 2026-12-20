# Lichtwerk

![Lichtwerk gallery showing the media grid, filters, and tag navigation](docs/images/gallery.png)

Lichtwerk is a self-hosted gallery for photos and videos in an existing media library. It uses Rust for the API, scanner, and preview worker, Svelte for the browser interface, and PostgreSQL for the catalog and job queue. The Rust web service serves the compiled Svelte files. Docker Compose runs the services using the published Docker image.

[GitHub repository](https://github.com/chr1st0ph3rGG/lichtwerk)

## Deploy with Docker Compose

Compose pulls `chr1st0ph3rgg/lichtwerk:latest` for the web service, indexer, and preview worker. The image is published for Linux AMD64 and ARM64. [Docker Hub](https://hub.docker.com/r/chr1st0ph3rgg/lichtwerk)

1. Download [`compose.yaml`](compose.yaml) and [`.env.example`](.env.example) into the same directory on the Docker host.
2. Copy `.env.example` to `.env` and set both passwords. The admin password must contain at least 12 characters. Use `.env` for application settings and credentials. Configure Docker images, ports, users, and host paths in `compose.yaml`.
3. Edit the host paths in `compose.yaml`. Set `x-originals.source` to your media directory, `x-cache.source` to the preview cache directory, and the database volume's `source` to the PostgreSQL data directory. Create the preview cache and database directories on persistent storage, preferably an SSD. The account specified in `x-app.user` needs read access to the media directory and write access to the preview cache. The PostgreSQL container manages its own data directory.
4. Create a file named `.gallery-source-id` in the media root. Set its contents to the value of `GALLERY_SOURCE_ID`. The scanner uses this marker to detect missing or incorrect mounts. Compose mounts the media root read-only.
5. Run `docker compose up -d` from that directory. Open the configured port on the Docker host, normally `3000`, and sign in using `GALLERY_ADMIN_PASSWORD`.

Host paths are bind mount sources. Inside the application containers the library is always mounted read-only at `/media/originals`, and the preview cache is mounted at `/var/cache/gallery`. Change the host port under `services.web.ports` if needed.

You can optionally manage the Compose stack through Dockge using the same `compose.yaml` and `.env`.

If access to the Docker Hub repository requires authentication, run `docker login` on the Docker host before pulling.

After signing in to a new catalog, check the media source under **Initial setup** and choose **Start first scan**. The first scan runs after confirmation, including when `GALLERY_SCAN_SECONDS=0`. After setup, start additional scans from **Import** or use the configured interval. Set the interval to zero to disable scheduled scans. Set `GALLERY_SECURE_COOKIE=true` when serving the gallery through an HTTPS reverse proxy. The default configuration is for a private network.

The catalog binds to the source ID when you complete setup. Existing catalogs that already have a source binding retain it and skip setup. Use a separate catalog for a different library. If you use a network share and the host remounts it after an outage, recreate the gallery containers if they still see the previous mount.

Optional Lua plugins can assign tags during scans. See [Lua scan plugins](docs/scan-plugins.md) for configuration and the API.

### Update

```bash
docker compose pull
docker compose up -d
```

Set `x-app.image` in `compose.yaml` to an exact version or digest to control which image Compose pulls. GitHub Actions publishes `latest` after CI passes on `main`. Version tags such as `v0.1.0` publish images tagged `0.1.0`.

## Organize your library

```text
Photos/
├── .gallery-source-id
├── Person A/
│   ├── Portrait.jpg
│   └── Studio/
│       ├── Photo.jpg
│       └── Extras/
│           └── Clip.mp4
└── Person B/
    └── Video.mp4
```

The first directory level represents people. Each first-level subdirectory within a person's folder is an album. Media in deeper subdirectories belong to that album. Photos and videos directly within a person's folder appear on that person's profile.

Open **Assignments** on an album to link people and apply tags. Individual media have independent assignments and tags. You can add someone even if they have no corresponding source folder.

Manual assignments are retained when a file changes at the same path. Moving a file to a new path gives it a new catalog ID. Selecting multiple tags matches items with all of them. Catalog data and existing previews remain available while the source is unavailable. Compatible videos play in the browser. Other formats can be downloaded as originals.

## Browse and edit tags

Use plain names such as `Favorites` or group them with a namespace such as `lighting::Window light`. The People and Albums pages show the `person::` and `album::` groups. Imported albums with the same name retain separate identities, and their source paths appear on the album cards.

Open a tag, person, or album and choose **Edit tag** to add a description or select a thumbnail. Choose a catalog photo or upload an image, with an optional crop. The automatic thumbnail remains stable while its source is eligible. Uploaded thumbnails are included in PostgreSQL backups.

Imported albums sort photos by number-aware filenames. Tag filters keep that order. Use **Reorder media** on a tag gallery to move items within that gallery, then **Restore automatic order** to clear the manual order.

Use **Select media** to tag several photos or videos at once. Click individual cards, Shift-click to select a range, or use **Select all loaded**. The selection stays active when you load another page. With **Tag selected media**, you can add or remove multiple tags in one action. Tags inherited from the source folders stay assigned.

## Operate the stack

- `GALLERY_WORKERS` controls concurrent preview jobs. The default is two CPU workers.
- `GALLERY_CACHE_MIB` controls the preview cache budget in MiB. The worker periodically evicts the least recently used previews. Requested previews can be regenerated from the originals.
- Back up PostgreSQL regularly, for example with `docker compose exec -T db pg_dump -U gallery -Fc gallery > gallery.dump`. This backup includes manually maintained tags and person assignments.
- The Compose stack uses PostgreSQL 17 on Alpine. When moving a catalog initialized with the Debian-based image, dump it and restore it into a fresh Alpine database directory to account for locale differences.
- Scan performance, suitable worker counts, and cache requirements depend on the files, storage, and network. Run `tests/scale.sql` only against a disposable database.

## Verify the application

See the [development harness guide](docs/development-harness.md) for a reproducible local or CI run, browser checks, and the scale profile.

Run `sh tests/fixture.sh /path/to/new-fixture` to generate three sample media files. Start an isolated instance with that source, `GALLERY_SOURCE_ID=fixture-library`, and a fresh database. Use `TEST_URL` and `TEST_PASSWORD` to configure the base URL and password for `python tests/smoke.py`. Set `TEST_FIXTURE` to that fixture directory to also test an outage, a recovery, and a preview version update. The test renames the marker and updates a file timestamp, so use only a disposable library.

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
| `crates/gallery/src/catalog.rs` | Queries, filters, and assignments |
| `crates/gallery/src/scan.rs` | Media scans, recovery, and file reconciliation |
| `crates/gallery/src/media.rs` | Preview jobs, FFmpeg, libvips, and cache |
| `crates/gallery/src/http.rs` | Authentication, HTTP API, and original-file streaming |
| `web/src/` | Svelte gallery and editing interface |
| `web/src/locales/en.js` | English UI messages, including accessibility labels and API error translations |
| `tests/` | API, browser, and catalog benchmark checks |

## License

Lichtwerk is licensed under the [GNU Affero General Public License, version 3](LICENSE) (AGPL-3.0-only).
