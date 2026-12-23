# Catalog v2: concrete album identities

This is an experimental schema and query contract, not an available catalog
migration. The application still uses its existing schema until the complete
read/write cutover is implemented and verified. Do not deploy or merge a
partial cutover.

## Why change the model?

The current catalog has one album tag shared by media in multiple sites.
A logical album is reconstructed as a pair of site and album tag, with a
derived count table and separate cover, order and position state. People
and album queries reconstruct these relationships across the library.
Instead, each actual album should have its own identifier; persistent
database objects should represent domain state, not the output of this join.

## Domain model

- Every site, album, person and arbitrary label is still a tag.
- Each media item has zero or one site (a nullable foreign key).
- An album has zero or one site. Its identifier is unique globally.
  The source key is unique within its site, or within the standalone scope
  if there is no site. Equal album names can exist in different sites.
- Media can belong to any number of albums in its own scope, and any number
  of people and arbitrary labels. Media and albums without a site are
  supported. There is no implicit default or synthetic Site.
- The media's site and the album's site must agree, including NULL.
  A site change that would violate existing album membership must explicitly
  resolve those memberships in the same transaction. The database refuses to
  silently reassign or discard them.
- Independent album and media labels remain supported. An album's Site is an
  intrinsic relationship rather than an independent tag link.
- The unified read-only `media_tag_assignments` view exposes Site like all
  other assigned tags for intersection filtering. No cache or second copy of
  site assignments is maintained.
- Album covers, metadata and manual order can use their real album tag ID.
  The same-named albums of different sites do not share these values.

A stored scope discriminator in the membership key is necessary for composite
foreign keys, not a denormalized summary. PostgreSQL verifies that it matches
both the media and the album. Ordinary tags do not carry the scope key.

## Query contract

The reference SQL selects album identifiers directly and paginates before
counting available images. People are also paginated before resolving their
albums. An independent person/album relation and a media-derived relation to
the same album are counted only once. Videos and unavailable media are
excluded from photo counts. There is no global logical album CTE and no
`site_album_counts` table in the candidate schema.

The reference queries cover default ID-ordered album and name-ordered people
pagination, optional site scope, and counts. They do not yet implement the
entire HTTP contract, combined filters, every sort mode, the mixed video/album
stream or covers.

## Cutover checklist

1. Convert scanner and Lua tag resolution. Resolve a site's tag before its
   album keys, preserve manual assignments for existing media, and reject
   contradictory multi-site plugin output with a useful scan error. Handle
   folder fallback albums and site-less media explicitly. Avoid splitting
   unrelated people or arbitrary tag identities.
2. Convert every label mutation, bulk assignment, filter, directory, album
   detail, gallery ordering and cover operation to real IDs. Validate
   mismatched scope before committing writes; leave unrelated labels intact.
3. Replace composite album routes and cursors with single album IDs; keep
   photo/video pagination and all supported sorts and filters. Update
   integration tests that depended on shared album IDs.
4. Implement a forward migration and catalog rebuild path. Do not modify
   deployed migration checksums. Inspect ambiguous legacy site assignments
   and report them rather than choosing an arbitrary site. Preserve originals,
   settings, and preview storage; document which catalog-only manual metadata
   is preserved and which would require reimport. Do not silently reset the
   deployed catalog.
5. Remove obsolete site-pair count triggers/table, logical album queries,
   site-specific cover/order tables and legacy source assignment columns once
   all their consumers are converted.
6. Run the existing Rust, browser and harness tests plus the SQL contract and
   large synthetic benchmark. Record timings and explain plans, then compare
   against the deployed diagnostics. Do not present candidate query timings
   as end-to-end application measurements.

## Executable tests

See [development harness](development-harness.md) for running the isolated
schema contract and scale fixture. Both scripts create a dedicated schema in
a transaction and roll it back. Use a disposable PostgreSQL 17 database, not
the deployed catalog.
