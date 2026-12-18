# Lichtwerk

Lichtwerk is a self-hosted gallery for photos and videos stored on a NAS. The Dockge stack uses Rust for the API, scanner, and preview worker, Svelte for the browser interface, and PostgreSQL for the catalog and job queue. The Rust web service serves the compiled Svelte files.

[GitHub repository](https://github.com/chr1st0ph3rGG/lichtwerk)

## Set up in Dockge

1. Place the project in the stack directory. The image build needs the Dockerfile and the source files in `crates/` and `web/`.
2. Copy `.env.example` to `.env`. Set both passwords and configure paths from the Docker host's perspective. The admin password must contain at least 12 characters.
3. Create the PostgreSQL data directory and preview cache directory on persistent storage, preferably an SSD. The account identified by `GALLERY_UID` and `GALLERY_GID` needs read access to the NAS and write access to the preview cache. The PostgreSQL container manages its own data directory.
4. Create a file named `.gallery-source-id` in the media root. Set its contents to the value of `GALLERY_SOURCE_ID`. The scanner uses this marker to detect missing or incorrect mounts. Compose mounts the media root read-only.
5. Build and start the stack in Dockge, or run `docker compose up -d --build` from the stack directory. Open the configured port on the Docker host, normally `3000`, and sign in using `GALLERY_ADMIN_PASSWORD`.

The first scan starts automatically with the default interval. Start additional scans from **Import**. Set `GALLERY_SCAN_SECONDS=0` for manual scans. Set `GALLERY_SECURE_COOKIE=true` when serving the gallery through an HTTPS reverse proxy. The default configuration is for a private network.

The catalog binds to the source ID on its first import. Use a separate catalog for a different library. If the Docker host remounts the share after an outage, recreate the gallery containers if they still see the previous mount.

## Organize your library

```text
PhotoModels/
├── .gallery-source-id
├── Model A/
│   ├── Portrait.jpg
│   └── Studio/
│       ├── Photo.jpg
│       └── Extras/
│           └── Clip.mp4
└── Model B/
    └── Video.mp4
```

The first directory level represents models. Each first-level subdirectory within a model's folder is an album. Media in deeper subdirectories belong to that album. Photos and videos directly within a model's folder appear on that model's profile.

Open **Assignments** on an album to link models and apply tags. Individual media have independent assignments and tags. You can also create a guest model without a corresponding NAS folder.

Manual assignments are retained when a file changes at the same path. Moving a file to a new path gives it a new catalog ID. Selecting multiple tags matches items with all of them. Catalog data and existing previews remain available during a NAS outage. Compatible videos play in the browser. Other formats can be downloaded as originals.

## Operate the stack

- `GALLERY_WORKERS` controls concurrent preview jobs. The default is two CPU workers.
- `GALLERY_CACHE_MIB` controls the preview cache budget in MiB. The worker periodically evicts the least recently used previews. Requested previews can be regenerated from the originals.
- Back up PostgreSQL regularly, for example with `docker compose exec -T db pg_dump -U gallery -Fc gallery > gallery.dump`. This backup includes manually maintained tags and model assignments.
- Scan performance, suitable worker counts, and cache requirements depend on the files, storage, and network. Run `tests/scale.sql` only against a disposable database.

## Verify the application

Run `sh tests/fixture.sh /path/to/new-fixture` to generate three sample media files. Start an isolated instance with that source, `GALLERY_SOURCE_ID=fixture-nas`, and a fresh database. Use `TEST_URL` and `TEST_PASSWORD` to configure the base URL and password for `python tests/smoke.py`. Set `TEST_FIXTURE` to that fixture directory to also test an outage, a recovery, and a preview version update. The test renames the marker and updates a file timestamp, so use only a disposable library.

The synthetic catalog benchmark uses two million entries, 400 models, and 8,000 albums. These local HTTP results were recorded over 24 sequential requests per filter with PostgreSQL 17 on a test environment with two CPU cores and 8 GiB of memory. Original-file reads and preview generation were outside the benchmark.

| Query | Median | p95 |
| --- | ---: | ---: |
| Unfiltered media | 4.7 ms | 10.7 ms |
| Common model | 6.1 ms | 39.7 ms |
| Two tags | 4.8 ms | 6.5 ms |
| Model and two tags | 9.4 ms | 32.7 ms |
| Filename search | 37.8 ms | 49.4 ms |

## Project layout

| Path | Responsibility |
| --- | --- |
| `crates/gallery/src/catalog.rs` | Queries, filters, and assignments |
| `crates/gallery/src/scan.rs` | NAS scans, recovery, and file reconciliation |
| `crates/gallery/src/media.rs` | Preview jobs, FFmpeg, libvips, and cache |
| `crates/gallery/src/http.rs` | Authentication, HTTP API, and original-file streaming |
| `web/src/` | Svelte gallery and editing interface |
| `web/src/locales/en.js` | English UI messages, including accessibility labels and API error translations |
| `tests/` | API, browser, and catalog benchmark checks |
