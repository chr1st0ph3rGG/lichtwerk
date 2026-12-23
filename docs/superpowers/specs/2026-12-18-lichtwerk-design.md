# Lichtwerk Architecture

## Scope

Lichtwerk catalogs several million photos and videos from an existing media library, including collections of 10–20 TB. The first release includes a gallery, person profiles, albums, a media viewer, combined filters, tags, manual person assignments, and scan and preview status. Person recognition and general video transcoding are possible future modules.

## Architecture

Docker Compose runs the web service, scanner, preview worker, and PostgreSQL. The web service, scanner, and worker share a Rust image and use different entry points. PostgreSQL stores the catalog and job queue. The initial deployment targets a private network with a local admin account. Only the web service exposes a port.

Separate background processes let operators scale or throttle scans and media processing independently from browser activity. A modular Rust workspace keeps the HTTP API, catalog, scanner, and media processing together. The HTTP service uses Axum and Tokio. SQLx handles PostgreSQL access and migrations. Workers use libvips for images and FFmpeg and ffprobe for videos.

The browser interface uses Svelte with Vite. The Rust web service serves the built files and API from the same origin. Node.js is used during the image build.

## Web interface

- The URL is the source of truth for the visible view. Paths name the page and its opened entity, such as `/media`, `/albums`, `/albums/3`, `/people`, `/people/7`, `/sites`, `/sites/5`, `/sites/5/albums/3`, `/tags/5`, and `/import`. Query parameters carry the gallery filters (`kind`, `q`, `tags`, `person`, `sort`) and the person profile tab (`view`). A reload restores the view and links to albums, people, sites, and tags can be shared. The web service answers every application path with the built `index.html`. Legacy `/people/<person>/albums/<album>` links resolve to the canonical route. A standalone `/albums/<album>` link redirects to the site-scoped route when the album belongs to one site, shows a site choice when it belongs to several, and only loads media directly for site-less albums.
- Opening a view pushes a history entry, so the browser buttons move between views. Changing a filter replaces the current entry, so the back button steps through views rather than through every keystroke. Native browser history restores the previous route, scroll position, filters, search query, sorting, and loaded listing pages for the session. In-app contextual back buttons are not rendered; ordinary navigation and browser history provide movement between views.
- A link that names an album, person, site, or tag the browser has not seen yet resolves it through the catalog before the gallery loads. A site-scoped album card carries its resolved site from the listing query so navigation never picks an arbitrary site from an album tag. Site-scoped album routes validate that the album belongs to the site, and the server applies the same site and album restriction to media listings, counts, preview warming, covers, ordering, tags, and pagination. A missing or invalid entry shows a not-found state with a link to its list.
- Components import the shared `api()` request helper from a module instead of receiving it as a prop. A rejected session is shared module state, so every caller observes it.

## Source and storage

- Compose mounts the media root read-only and requires the host source path to exist.
- Database storage and the reproducible preview cache are separate. A local SSD is recommended.
- PostgreSQL backups include tags and manual assignments.
- The scanner checks the identity of each media directory before scanning and again before marking unseen files as missing. Only a complete scan of the same source can mark files missing. Files returning to the same path regain their existing assignments.
- Hidden entries, `lost+found`, `@eaDir`, and directory names configured through `GALLERY_SCAN_EXCLUDES` are skipped at any depth. Person and album tags are only created when a directory contains imported media, so empty folders do not create catalog entries.
- Unreadable directories and entries that disappear during a scan are skipped and reported in the scan status and logs. Only the affected subtree is excluded from missing-file reconciliation for that scan; other directories continue to import and reconcile normally.
- The HTTP API can rename a tag through `POST /api/tags/{id}` with `name` and delete a tag through `DELETE /api/tags/{id}`. Imported people keep their folder identity after a rename, and imported albums keep their source-path identity.
- Unavailable media rows are kept, not deleted. A missing file is marked `available=false` and retains its catalog row, tags, and assignments; scans do not purge unavailable entries.

## Folder and catalog rules

- The first directory level represents people. The first subdirectory inside a person's folder represents an album. Deeper levels belong to that album. Media stored directly in a person's folder appear on their profile.
- Media identity combines source and relative path. Albums have their own catalog IDs and inherit the initial person assignment from their folder.
- People, albums, and general tags use stable tag IDs with optional namespaces. Imported albums with the same title remain distinct by source path. Media may belong to more than one album tag.
- Person and general tag keys fold names to lowercase (`name:<lowercase>`), so source folders such as `Anna` and `anna` resolve to the same person tag. The stored display name keeps the spelling seen first.
- Tag upserts use a no-op `DO UPDATE SET tag_key=excluded.tag_key` only so `INSERT ... RETURNING` also returns existing tag IDs. Every scan therefore rewrites the person and album tag rows; the `tags` table is small enough that the resulting table bloat is acceptable.
- Albums and individual media each have independent many-to-many links to people and tags. An album assignment alone does not assign that person to every file in the album.
- Filters cover person, album, media type, and tags. Combined tags use intersection. Album queries use album assignments and media queries use individual assignments.
- Replacing a file at the same path preserves manual assignments. Moving or renaming it creates a new catalog entry on the next scan.

## Gallery order

- Imported albums follow the source gallery's filename sequence. Compare digit runs numerically so that `001.jpg`, `2.jpg`, and `10.jpg` appear in that order. Use the relative path and media ID to break ties and keep pagination stable.
- Within an album, additional tag filters narrow the gallery while preserving the album's order. Adding or removing a tag assignment does not change the order of the other photos.
- An optional manual order can belong to a tag's gallery. The same photo can occupy a different position in another tag's gallery.

## Tag views and descriptions

- A tag group can provide a dedicated view. For example, `person::` opens the people directory with portrait cards and a profile per tag, and `site::` opens the Sites directory with cards showing representative covers and distinct album counts plus a site detail view listing album cards. The profile and site views reuse the same tag assignments and media filters as the main gallery. Groups without a dedicated view use the standard tag gallery.
- Site membership for an album combines explicit album-level `site::` assignments with `site::` tags on the album's available photos. The logical identity of a site album is `(site_id, album_id)`: album cards, counts, covers, previews, manual ordering, tags, and thumbnail selection are scoped to that pair while sharing the underlying album tag and media IDs. Media retrieval for a site album requires membership in both that site and that album, and results are never restricted to the person it was opened through. A person's album cards resolve from the person's actual media associations and applicable explicit person-album and album-site links rather than an album's global site list. Clicking a site tag elsewhere opens the Sites detail view, while selecting it as a gallery filter keeps generic gallery filtering. Pagination cursors for logical album cards include the site so identical album IDs remain distinct across pages.
- Per-site photo counts for each album are cached in a derived catalog table maintained by `media_tags` and media availability triggers, and rebuilt with the catalog during a catalog rebuild. Queries combine this cache with explicit album-level site assignments.
- Every tag can have an optional plain-text description, including tags without a namespace. Users can edit or clear it in the tag editor. The standard tag page and dedicated detail views display the description when present.

## Tag thumbnails

Every tag can have its own thumbnail, including tags without a namespace. A person tag uses its thumbnail as the profile image. An album tag uses its thumbnail as the album cover. List and detail views share the same selection for a given tag.

- In automatic mode, randomly select an eligible photo once and keep that selection across reloads, restarts, and scans while the photo remains available and eligible. A tag draws from photos in its gallery. For a person tag, these are photos individually assigned to the person. For an album tag, these are photos in the album.
- In the tag editor, users can select a catalog photo or upload their own image, even for a tag with an empty gallery. They can use the whole image or preview and save a crop. Save the choice and crop independently of the generated thumbnail.
- A manual choice takes precedence over automatic selection. **Use automatic thumbnail** clears the override. If the selected image is temporarily unavailable, show an automatic thumbnail or a placeholder and retain the saved override so it can return when the image does. Site albums use their own cover selection and automatic candidate restricted to that site's media; the global album tag keeps its own cover when the album is site-less.
- Store saved custom thumbnails in PostgreSQL and include them in backups. Generate automatic thumbnails through the existing media pipeline. Keep those generated thumbnails in the preview cache and read catalog originals from the read-only media directory.
- Resolve thumbnails through bounded catalog queries. Lists use the saved selection without picking a random photo on every request.

## Scans, previews, and playback

- Scans process bounded batches and persist directory jobs for recovery after a restart. Repeated scans use file size and modification time to identify changes. Database errors during a scan are retried, but a scan stops with `failed` after three failed attempts so a persistent database error cannot loop forever. A catalog rebuild imports into a staging catalog while the previous catalog keeps serving and accepting writes, then swaps the catalog tables in a short transaction so failures leave the previous catalog intact.
- Preview jobs use bounded concurrency and retry failed work. Visible items take priority. Preview filenames are versioned, and files are published atomically. The worker fills missing grid thumbnails in the background, and while an album is open it prepares large photo previews for that logical album (site and album when site-scoped). Evicted previews regenerate on demand.
- The gallery uses cursor pagination and windowed rendering. The photo viewer loads a larger preview. Browser-compatible videos stream via HTTP byte ranges. Unsupported codecs use a poster and offer the original file for download.

## Acceptance

Verify the library hierarchy, shared album tags across sites, tag intersections, rescans, restarts, and an unavailable media source with a disposable media fixture. Verify that a site-scoped album never exposes or counts another site's photos, that legacy standalone album links redirect or ask for a site, and that per-site covers, ordering, previews, and pagination remain independent. Measure filtered API latency and cache use separately against several million synthetic catalog rows. Real import throughput and worker settings depend on source storage, filesystem, and media distribution.

For person tags, album tags, and tags without a namespace, verify that the automatic selection survives reloads and rescans, a saved image or crop takes precedence, a missing source has a fallback, and resetting restores automatic selection. Verify that an empty tag can use an uploaded thumbnail.

Check that a person tag opens its dedicated view, a tag group without a dedicated view opens the standard gallery, editing a tag description is reflected in the detail view, and clearing the description hides it.

Import a gallery with numbered filenames and verify numeric order across pages. Apply a tag filter and rescan the source to verify that the remaining photos keep their relative order.
