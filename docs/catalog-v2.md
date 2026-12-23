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

## Upgrade

Migration 0019 replaces the old derived site counts and site-specific album
state. It splits old album tags by actual media Site, preserving one original
ID and allocating new IDs for other scopes. Independent labels are copied and
the old site-specific cover and ordering state is migrated. Old explicit
album Site labels cannot override the actual media scope. Imported album/person
links are replaced by traversal through photo memberships. Non-album tags,
original files, settings and preview storage are not reset.

Legacy media with multiple Site labels prevent migration rather than being
silently reassigned. Correct those assignments or update the scan plugin and
rebuild on the previous version before upgrading. A catalog rebuild discards
catalog-only manual metadata, as before. Back up the database before upgrading.
Existing saved URLs to split album IDs may need to be reopened from the library.
The existing Site routes and cursor formats remain compatible with the new
globally unique album IDs.
