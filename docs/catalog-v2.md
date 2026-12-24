# Catalog: concrete album identities

The catalog continues to model people, sites, albums and arbitrary labels as
tags. PostgreSQL stores the relationships directly, without aggregate count
tables or reconstructed site/album identities.

- Each media item and album has zero or one Site. NULL is a normal standalone
  scope. Album keys are unique within their Site or standalone scope.
- Each album has a globally unique tag ID and independent description, cover
  and ordering. Media can belong to multiple albums in the same scope.
- People and arbitrary labels have many-to-many media assignments. Direct
  album labels remain independent.
- A person appears in an album's people associations when at least one
  available photo has that person's tag, even without a direct album label.
  A direct label also associates the album with the person. The two paths are
  deduplicated by real album ID.
- Composite foreign keys enforce that media and album scopes match exactly.
  To change a scope, explicitly remove incompatible album memberships first.
  Bulk operations are transactional. A second Site is rejected.
- The read-only assignment views expose the single stored Site relationship
  for ordinary tag filters. They do not cache rows or counts.

- Person-filtered album lists resolve the distinct album IDs from the person's
  actual photo and album edges before paging. Person-specific media filters
  read the typed edge directly. Site directory counts and explicitly linked
  album eligibility use bounded photo-existence probes; counts remain exact
  and reflect catalog changes immediately.

## Database baseline reset

The initial migration (`0001_init.sql`) creates the current schema directly.
The previous 19-migration history has been retired. An existing database
from the old history is not compatible with this baseline: SQLx validates
migration versions and checksums and will reject it.

Stop the gallery stack, retain a backup of the old catalog if needed, and
configure a new empty PostgreSQL data directory and a fresh preview cache.
Start the stack, confirm the media source and run the first import. Original
media and externally configured Lua scripts are untouched; catalog-only
manual tags, assignments, covers, descriptions, order and persisted preview
settings are not transferred. Do not clear the migration history manually or
point the database at the media directory.

Subsequent schema changes must use forward migrations beginning at 0002.
