# Value-encoded pagination cursors

## Context

Catalog lists page with keyset pagination, but cursors carried only a row id.
Each page query re-read the anchor row's sort keys from the database and
compared against them. When the anchor row disappeared between two pages, the
tuple comparison silently produced no rows, so an emptied page had to run a
second existence query to tell "end of list" from a vanished anchor and return
`StaleCursor`. Deleting content therefore made the next page fail, and every
list repeated the same sort-key decision in its cursor predicate, inner
`ORDER BY`, outer re-order, and stale-anchor check.

## Decision

Cursors encode the sort-key values of the last returned row, like keyset
pagination normally does. The wire token is URL-safe base64 over a small JSON
payload (`{"k":...}`), and every list emits only its own variants:

- Media: default id, name key, date key, album `(filename_order, path, id)`,
  and manual `(tag, position, filename_order, path, id)`.
- Albums and site albums: default `(is_video, id, site_key)`, name or date
  sort keys plus the same tie-breakers.
- Directory albums, directory tags, and sites: name or date key plus id (and
  site key for directory album cards), with the implicit default name sort
  distinguished from an explicit `sort=name_*` request.

Each list selects the needed key columns next to its items, derives the next
cursor from the last returned row, and compares the cursor's bound values
directly in the page predicate. Validation lives in pure per-list helpers
(`media_position`, `directory_tag_position`, `directory_album_position`,
`site_position`, `site_album_position`, `album_position`) that reject a cursor
from another list, another ordering, or another tag scope with
`PageError::InvalidCursor`, mapped to HTTP 400 `invalid_cursor`.

## Trade-offs

- Cursors are larger because names, keys, and paths travel base64-encoded in
  the token. They are still opaque to callers and contain no data the caller
  cannot already see.
- A deleted or filtered-out anchor no longer invalidates a cursor: the next
  page resumes from the stored position, and `StaleCursor` no longer exists.
  Wrong-list and wrong-ordering cursors remain rejected.
- Bound cursor values must match the SQL expression type and collation
  (`lower(name)` text, `COALESCE(position, max)` bigint, `path COLLATE "C"`).
  The cursor shape and per-list acceptance tests cover that mapping without
  asserting generated SQL text.
