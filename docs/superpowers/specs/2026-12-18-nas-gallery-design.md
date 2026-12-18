# Lichtwerk for Dockge

## Scope

Lichtwerk catalogs several million photos and videos from an existing 10–20 TB NAS library. The first release includes a gallery, model profiles, albums, a media viewer, combined filters, tags, manual model assignments, and scan and preview status. Person recognition and general video transcoding are possible future modules.

## Architecture

A Dockge stack runs the web service, scanner, preview worker, and PostgreSQL. The web service, scanner, and worker share a Rust image and use different entry points. PostgreSQL stores the catalog and job queue. The initial deployment targets a private network with a local admin account. Only the web service exposes a port.

Separate background processes let operators scale or throttle scans and media processing independently from browser activity. A modular Rust workspace keeps the HTTP API, catalog, scanner, and media processing together. The HTTP service uses Axum and Tokio. SQLx handles PostgreSQL access and migrations. Workers use libvips for images and FFmpeg and ffprobe for videos.

The browser interface uses Svelte with Vite. The Rust web service serves the built files and API from the same origin. Node.js is used during the image build.

## Source and storage

- Compose mounts the media root read-only and requires the host source path to exist.
- Database storage and the reproducible preview cache are separate. A local SSD is recommended.
- PostgreSQL backups include tags and manual assignments.
- The scanner checks the NAS marker before a scan and before marking unseen files as missing. Only a complete scan of the same source can mark files missing. Files returning to the same path regain their existing assignments.

## Folder and catalog rules

- The first directory level represents models. The first subdirectory inside a model folder represents an album. Deeper levels belong to that album. Media stored directly in a model folder appear on the model profile.
- Media identity combines source and relative path. Albums have their own catalog IDs and inherit the initial model assignment from their folder.
- Albums and individual media each have independent many-to-many links to models and tags. An album assignment alone does not assign that model to every file in the album.
- Filters cover model, album, media type, and tags. Combined tags use intersection. Album queries use album assignments and media queries use individual assignments.
- Replacing a file at the same path preserves manual assignments. Moving or renaming it creates a new catalog entry on the next scan.

## Scans, previews, and playback

- Scans process bounded batches and persist directory jobs for recovery after a restart. Repeated scans use file size and modification time to identify changes.
- Preview jobs use bounded concurrency and retry failed work. Visible items take priority. Preview filenames are versioned, and files are published atomically. Evicted previews regenerate on demand.
- The gallery uses cursor pagination and windowed rendering. The photo viewer loads a larger preview. Browser-compatible videos stream via HTTP byte ranges. Unsupported codecs use a poster and offer the original file for download.

## Acceptance

Verify the library hierarchy, shared albums, tag intersections, rescans, restarts, and a NAS outage with a disposable media fixture. Measure filtered API latency and cache use separately against several million synthetic catalog rows. Real import throughput and worker settings depend on the NAS, storage, and media distribution.
