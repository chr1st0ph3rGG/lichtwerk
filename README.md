<p align="center">
  <img src="web/public/mark.svg" alt="lichtwerk logo" width="96" height="96" />
</p>

<h1 align="center">lichtwerk</h1>

<p align="center">A self-hosted gallery for your existing photo and video library.</p>

<p align="center">
  <a href="https://github.com/lichtwerk-gallery/lichtwerk/actions/workflows/publish.yml?query=branch%3Amain"><img src="https://github.com/lichtwerk-gallery/lichtwerk/actions/workflows/publish.yml/badge.svg?branch=main&amp;event=push" alt="Build and publish" /></a>
  <a href="https://codecov.io/gh/lichtwerk-gallery/lichtwerk"><img src="https://codecov.io/gh/lichtwerk-gallery/lichtwerk/branch/main/graph/badge.svg" alt="Code coverage" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--only-blue" alt="AGPL-3.0-only" /></a>
  <a href="https://github.com/lichtwerk-gallery/lichtwerk/pkgs/container/lichtwerk"><img src="https://img.shields.io/badge/container-GHCR-blue?logo=github" alt="Container image" /></a>
</p>

> [!WARNING]
> lichtwerk is in early development and has no versioned releases yet. **Every update can introduce breaking changes.** Database, configuration and catalog compatibility are not guaranteed. Updates may require a complete reinstall or reimport, and manual catalog edits may be lost. Do not enable unattended updates.

![lichtwerk gallery](docs/images/gallery.png)

## Features

- Index existing folders without moving or modifying original files.
- Browse photos and videos by people, albums, sites and tags.
- Search, combine tag filters, bulk edit tags, customize covers and reorder galleries.
- Automatically classify media by folder structure or custom Lua plugins.
- Generate thumbnails, photo previews and video stills in the background.
- Schedule scans and protect the catalog against temporary media source outages.

## Quick start

Docker Compose on Linux (AMD64 or ARM64). The public image is [`ghcr.io/lichtwerk-gallery/lichtwerk:latest`](https://github.com/lichtwerk-gallery/lichtwerk/pkgs/container/lichtwerk).

1. Download [`compose.yaml`](compose.yaml) and [`.env.example`](.env.example) into the same directory.
2. Copy `.env.example` to `.env` and set `GALLERY_DB_PASSWORD` and `GALLERY_ADMIN_PASSWORD`. Only leave the admin password empty on a trusted private network.
3. In `compose.yaml`, set the media directory under `x-originals.source` and PostgreSQL data directory under `services.db.volumes`. The user in `x-app.user` needs read access to the media.
4. Start the stack:

   ```bash
   docker compose up -d
   ```

5. Open port `3000` on your Docker host and choose **Start first scan** under **Initial setup**.

## Documentation

- [Deployment, configuration and updates](docs/deployment.md)
- [Library organization and editing](docs/library.md)
- [Lua scan plugins](docs/scan-plugins.md)
- [Catalog model](docs/catalog-v2.md)
- [Development and testing](docs/development-harness.md)

## Stack

Rust (Axum), Svelte, PostgreSQL, libvips and FFmpeg.

## License

[GNU Affero General Public License v3.0](LICENSE) (AGPL-3.0-only).
