use super::{
    ALBUM_CARD_COUNT, Cursor, Filter, Page, PageError, Sort, pattern, push_album_cards,
    push_logical_albums,
};
use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, Postgres, QueryBuilder};

#[derive(Serialize, Deserialize, FromRow)]
pub struct Term {
    pub id: i64,
    pub name: String,
    pub namespace: String,
    pub description: Option<String>,
    pub source_path: Option<String>,
    pub manual_order: bool,
}

#[derive(Serialize, FromRow)]
pub struct DirectoryEntry {
    #[serde(flatten)]
    #[sqlx(flatten)]
    tag: Term,
    site_id: Option<i64>,
    site_name: Option<String>,
    media_count: Option<i64>,
    album_count: Option<i64>,
    video_count: Option<i64>,
    image_count: Option<i64>,
}

#[derive(Serialize)]
pub struct Options {
    people: Vec<Term>,
    albums: Vec<Term>,
    tags: Vec<Term>,
}

/// Adds the CTEs that count a person's logical album cards for the persons on
/// the current `page`. Counting all page persons in one set-based pass avoids
/// running a correlated per-person scan over the media catalog.
fn push_person_count_ctes(builder: &mut QueryBuilder<'_, Postgres>) {
    builder.push(
        ", album_tags AS MATERIALIZED (
           SELECT id FROM tags WHERE namespace='album'
         ), site_tags AS MATERIALIZED (
           SELECT id FROM tags WHERE namespace='site'
         ), albums_with_images AS MATERIALIZED (
           SELECT DISTINCT mt.tag_id AS album_id
           FROM media_tags mt
           JOIN album_tags at ON at.id=mt.tag_id
           JOIN media m ON m.id=mt.media_id AND m.available AND m.kind='image'
         ), person_media AS MATERIALIZED (
           SELECT pt.tag_id AS person_id, pt.media_id
           FROM page p
           JOIN media_tags pt ON pt.tag_id=p.id
           JOIN media m ON m.id=pt.media_id AND m.available AND m.kind='image'
           WHERE p.namespace='person'
         ), person_albums AS (
           SELECT DISTINCT pm.person_id, mt.tag_id AS album_id
           FROM person_media pm
           JOIN media_tags mt ON mt.media_id=pm.media_id
           JOIN albums_with_images ai ON ai.album_id=mt.tag_id
           UNION
           SELECT DISTINCT l.owner_tag_id, l.tag_id
           FROM tag_links l
           JOIN page p ON p.id=l.owner_tag_id AND p.namespace='person'
           JOIN albums_with_images ai ON ai.album_id=l.tag_id
         ), manual_albums AS (
           SELECT DISTINCT ml.tag_id AS person_id, ml.owner_tag_id AS album_id
           FROM tag_links ml
           JOIN page p ON p.id=ml.tag_id AND p.namespace='person'
           JOIN albums_with_images ai ON ai.album_id=ml.owner_tag_id
           WHERE NOT ml.imported
         ), explicit_site_albums AS (
           SELECT l.owner_tag_id AS album_id, l.tag_id AS site_id
           FROM tag_links l
           JOIN site_tags st ON st.id=l.tag_id
           JOIN album_tags at ON at.id=l.owner_tag_id
         ), person_cards AS (
           SELECT pm.person_id, st.tag_id AS site_id, at.tag_id AS album_id
           FROM person_media pm
           JOIN media_tags at ON at.media_id=pm.media_id
           JOIN album_tags ai ON ai.id=at.tag_id
           JOIN media_tags st ON st.media_id=pm.media_id
           JOIN site_tags si ON si.id=st.tag_id
           UNION
           SELECT pa.person_id, esa.site_id, pa.album_id
           FROM person_albums pa
           JOIN explicit_site_albums esa ON esa.album_id=pa.album_id
           UNION
           SELECT ma.person_id, sc.site_id, sc.album_id
           FROM manual_albums ma
           JOIN site_album_counts sc ON sc.album_id=ma.album_id
           WHERE sc.media_count>0
           UNION
           SELECT ma.person_id, esa.site_id, ma.album_id
           FROM manual_albums ma
           JOIN explicit_site_albums esa ON esa.album_id=ma.album_id
           UNION
           SELECT pa.person_id, NULL::bigint, pa.album_id
           FROM person_albums pa
           WHERE NOT EXISTS (
             SELECT 1 FROM logical_albums la WHERE la.album_id=pa.album_id
           )
         ), person_album_counts AS (
           SELECT person_id, count(*)::bigint AS album_count
           FROM person_cards
           GROUP BY person_id
         )",
    );
}

pub async fn directory(
    state: &State,
    filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<DirectoryEntry>, PageError> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let album_scope = matches!(filter.scope.as_deref(), None | Some("") | Some("album"))
        && matches!(filter.namespace.as_deref(), None | Some("album"));
    if !album_scope {
        return directory_tags(state, filter, cursor, limit, sort).await;
    }
    let sort_expr = match filter.sort {
        None => "e.name",
        Some(_) => "lower(e.name)",
    };
    let lookup_expr = match filter.sort {
        None => "name",
        Some(_) => "lower(name)",
    };
    let mut builder = QueryBuilder::new("WITH ");
    push_album_cards(&mut builder, None, None, true);
    let include_tags =
        filter.scope.as_deref() != Some("album") && filter.namespace.as_deref() != Some("album");
    builder.push(", entries AS (");
    if include_tags {
        builder.push(
            "SELECT t.id,NULL::bigint AS site_id,NULL::text AS site_name,t.name,t.namespace,
                    COALESCE(t.description,t.lua_description) AS description,t.source_path,
                    t.manual_order,false AS is_album
             FROM tags t WHERE t.namespace<>'album'
             UNION ALL ",
        );
    }
    builder.push(
        "SELECT c.album_id AS id,c.site_id,s.name AS site_name,a.name,'album'::text AS namespace,
                COALESCE(a.description,a.lua_description) AS description,a.source_path,
                a.manual_order,true AS is_album
         FROM cards c
         JOIN tags a ON a.id=c.album_id AND a.namespace='album'
         LEFT JOIN tags s ON s.id=c.site_id
       ), page AS (
         SELECT e.id,e.site_id,e.site_name,e.name,e.namespace,e.description,e.source_path,
                e.manual_order,e.is_album
         FROM entries e WHERE true",
    );
    if let Some(query) = filter.q.as_deref().filter(|query| !query.trim().is_empty()) {
        let needle = pattern(query);
        builder
            .push(" AND (e.name ILIKE ")
            .push_bind(needle.clone())
            .push(" OR e.namespace||'::'||e.name ILIKE ")
            .push_bind(needle)
            .push(")");
    }
    let cursor_id = cursor.and_then(Cursor::directory_tag_id);
    let cursor_site = match cursor {
        Some(Cursor::SiteAlbum(site, _)) => site,
        _ => 0,
    };
    if let Some(id) = cursor_id {
        if sort.by_name() {
            let key: Option<String> =
                sqlx::query_scalar(&format!("SELECT {lookup_expr} FROM tags WHERE id=$1"))
                    .bind(id)
                    .fetch_optional(&state.db)
                    .await?;
            let key = key.ok_or(PageError::StaleCursor)?;
            builder
                .push(" AND (")
                .push(sort_expr)
                .push(",e.id,COALESCE(e.site_id,0)::bigint) ")
                .push(sort.after())
                .push(" (")
                .push_bind(key)
                .push(",")
                .push_bind(id)
                .push(",")
                .push_bind(cursor_site)
                .push(")");
        } else {
            builder
                .push(" AND (e.id,COALESCE(e.site_id,0)::bigint) ")
                .push(sort.after())
                .push(" (")
                .push_bind(id)
                .push(",")
                .push_bind(cursor_site)
                .push(")");
        }
    }
    sort.order(
        &mut builder,
        &[sort_expr, "e.id", "COALESCE(e.site_id,0)::bigint"],
    );
    builder
        .push(" LIMIT ")
        .push_bind(i64::from(limit + 1))
        .push(")");
    let include_people = include_tags;
    if include_people {
        push_person_count_ctes(&mut builder);
    }
    builder
        .push(
            ", person_media_counts AS (
           SELECT r.tag_id,
                  count(*) FILTER (WHERE m.kind='video') AS videos,
                  count(*) FILTER (WHERE m.kind='image') AS images
           FROM page p JOIN media_tags r ON r.tag_id=p.id
           JOIN media m ON m.id=r.media_id
           WHERE p.namespace='person' AND m.available
           GROUP BY r.tag_id
         ) SELECT c.id,c.site_id,c.site_name,c.name,c.namespace,c.description,c.source_path,
                  c.manual_order,
                  CASE WHEN c.is_album THEN ",
        )
        .push(ALBUM_CARD_COUNT);
    if include_people {
        builder.push(
            " END AS media_count,
                  CASE WHEN c.namespace='person' THEN COALESCE(pac.album_count,0) END AS album_count,
                  CASE WHEN c.namespace='person' THEN COALESCE(pmc.videos,0) END AS video_count,
                  CASE WHEN c.namespace='person' THEN COALESCE(pmc.images,0) END AS image_count
           FROM page c LEFT JOIN person_media_counts pmc ON pmc.tag_id=c.id
           LEFT JOIN person_album_counts pac ON pac.person_id=c.id",
        );
    } else {
        builder.push(
            " END AS media_count,
                  NULL::bigint AS album_count,
                  CASE WHEN c.namespace='person' THEN COALESCE(pmc.videos,0) END AS video_count,
                  CASE WHEN c.namespace='person' THEN COALESCE(pmc.images,0) END AS image_count
           FROM page c LEFT JOIN person_media_counts pmc ON pmc.tag_id=c.id",
        );
    }
    let outer_sort = match filter.sort {
        None => "c.name",
        Some(_) => "lower(c.name)",
    };
    sort.order(
        &mut builder,
        &[outer_sort, "c.id", "COALESCE(c.site_id,0)::bigint"],
    );
    let mut items: Vec<DirectoryEntry> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| {
            if item.tag.namespace == "album" {
                if let Some(site) = item.site_id {
                    Cursor::SiteAlbum(site, item.tag.id)
                } else {
                    Cursor::Album(item.tag.id)
                }
            } else {
                Cursor::Tag(item.tag.id)
            }
        })
    } else {
        None
    };
    Ok(Page { items, next })
}

async fn directory_tags(
    state: &State,
    filter: Filter,
    cursor: Option<Cursor>,
    limit: u32,
    sort: Sort,
) -> Result<Page<DirectoryEntry>, PageError> {
    let mut builder = QueryBuilder::new("WITH ");
    push_logical_albums(&mut builder);
    builder.push(
        ", page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags WHERE true",
    );
    match filter.scope.as_deref() {
        Some("person") => builder.push(" AND namespace='person'"),
        Some("album") => builder.push(" AND false"),
        Some("general") => builder.push(" AND namespace NOT IN ('person','album')"),
        _ => &mut builder,
    };
    if let Some(namespace) = filter.namespace.as_deref() {
        builder
            .push(" AND namespace=")
            .push_bind(namespace.to_owned());
    }
    if filter.scope.as_deref() == Some("person") {
        match filter.initial {
            Some('#') => {
                builder.push(" AND name COLLATE \"C\" !~ '^[A-Za-z]'");
            }
            Some(letter) if letter.is_ascii_alphabetic() => {
                builder
                    .push(" AND name COLLATE \"C\" ILIKE ")
                    .push_bind(format!("{letter}%"));
            }
            _ => {}
        }
    }
    if let Some(query) = filter.q.as_deref().filter(|query| !query.trim().is_empty()) {
        let needle = pattern(query);
        builder
            .push(" AND (name ILIKE ")
            .push_bind(needle.clone())
            .push(" OR namespace||'::'||name ILIKE ")
            .push_bind(needle)
            .push(")");
    }
    let name_order = match filter.sort {
        None => "name",
        Some(_) => "lower(name)",
    };
    let cursor_id = cursor.and_then(Cursor::directory_tag_id);
    if let Some(id) = cursor_id {
        if sort.by_name() {
            let mut lookup = QueryBuilder::new("SELECT ");
            lookup.push(name_order).push(" FROM tags WHERE id=");
            lookup.push_bind(id);
            let key: Option<String> = lookup
                .build_query_scalar()
                .fetch_optional(&state.db)
                .await?;
            let key = key.ok_or(PageError::StaleCursor)?;
            builder
                .push(" AND (")
                .push(name_order)
                .push(",id) ")
                .push(sort.after())
                .push(" (")
                .push_bind(key)
                .push(",")
                .push_bind(id)
                .push(")");
        } else {
            builder
                .push(" AND id ")
                .push(sort.after())
                .push(" ")
                .push_bind(id);
        }
    }
    if sort.by_name() {
        sort.order(&mut builder, &[name_order, "id"]);
    } else {
        sort.order(&mut builder, &["id"]);
    }
    builder
        .push(" LIMIT ")
        .push_bind(i64::from(limit + 1))
        .push(")");
    let include_people = matches!(filter.scope.as_deref(), None | Some("") | Some("person"))
        && matches!(
            filter.namespace.as_deref(),
            None | Some("") | Some("person")
        );
    if include_people {
        push_person_count_ctes(&mut builder);
    }
    builder.push(
        ", person_media_counts AS (
               SELECT r.tag_id,
                      count(*) FILTER (WHERE m.kind='video') AS videos,
                      count(*) FILTER (WHERE m.kind='image') AS images
               FROM page p JOIN media_tags r ON r.tag_id=p.id
               JOIN media m ON m.id=r.media_id
               WHERE p.namespace='person' AND m.available
               GROUP BY r.tag_id
             ) SELECT c.id,NULL::bigint AS site_id,NULL::text AS site_name,c.name,c.namespace,
                      c.description,c.source_path,c.manual_order,NULL::bigint AS media_count,
                      ",
    );
    if include_people {
        builder.push(
            "CASE WHEN c.namespace='person' THEN COALESCE(pac.album_count,0) END AS album_count,
                      CASE WHEN c.namespace='person' THEN COALESCE(pmc.videos,0) END AS video_count,
                      CASE WHEN c.namespace='person' THEN COALESCE(pmc.images,0) END AS image_count
               FROM page c LEFT JOIN person_media_counts pmc ON pmc.tag_id=c.id
               LEFT JOIN person_album_counts pac ON pac.person_id=c.id",
        );
    } else {
        builder.push(
            "NULL::bigint AS album_count,
                      CASE WHEN c.namespace='person' THEN COALESCE(pmc.videos,0) END AS video_count,
                      CASE WHEN c.namespace='person' THEN COALESCE(pmc.images,0) END AS image_count
               FROM page c LEFT JOIN person_media_counts pmc ON pmc.tag_id=c.id",
        );
    }
    if sort.by_name() {
        let name_order = if filter.sort.is_none() {
            "c.name"
        } else {
            "lower(c.name)"
        };
        sort.order(&mut builder, &[name_order, "c.id"]);
    } else {
        sort.order(&mut builder, &["c.id"]);
    }
    let mut items: Vec<DirectoryEntry> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Tag(item.tag.id))
    } else {
        None
    };
    Ok(Page { items, next })
}

pub async fn options(state: &State, filter: Filter) -> sqlx::Result<Options> {
    async fn group(state: &State, needle: &str, namespace: &str) -> sqlx::Result<Vec<Term>> {
        sqlx::query_as!(
            Term,
            "SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags
             WHERE (($2 = '*' AND namespace NOT IN ('person','album')) OR namespace=$2)
               AND (name ILIKE $1 OR namespace||'::'||name ILIKE $1)
             ORDER BY name,id LIMIT 100",
            needle,
            namespace
        )
        .fetch_all(&state.db)
        .await
    }
    let needle = pattern(filter.q.as_deref().unwrap_or(""));
    let (people, albums, tags) = tokio::try_join!(
        group(state, &needle, "person"),
        group(state, &needle, "album"),
        group(state, &needle, "*"),
    )?;
    Ok(Options {
        people,
        albums,
        tags,
    })
}

pub async fn get_tag(state: &State, id: i64) -> sqlx::Result<Term> {
    sqlx::query_as!(
        Term,
        "SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags WHERE id=$1",
        id
    )
    .fetch_one(&state.db)
    .await
}

pub fn tag_parts(input: &str) -> Option<(String, &str)> {
    let (namespace, name) = input.trim().split_once("::").unwrap_or(("", input.trim()));
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 120
        || name.chars().any(char::is_control)
        || name.contains("::")
        || namespace.len() > 32
        || !namespace
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return None;
    }
    Some((namespace.to_ascii_lowercase(), name))
}

pub(super) async fn upsert_tag(
    connection: &mut PgConnection,
    namespace: &str,
    name: &str,
) -> sqlx::Result<Term> {
    // The no-op update lets RETURNING return existing tags; it rewrites the row
    // on every upsert, which is acceptable for the small tags table.
    sqlx::query_as!(
        Term,
        "INSERT INTO tags(namespace,name,tag_key) VALUES($1,$2,$3)
         ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key
         RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
        namespace,
        name,
        format!("name:{}", name.to_lowercase())
    )
    .fetch_one(connection)
    .await
}

pub async fn create_person(state: &State, name: &str) -> sqlx::Result<Term> {
    upsert_tag(&mut *state.db.acquire().await?, "person", name).await
}

pub async fn create_tag(state: &State, namespace: &str, name: &str) -> sqlx::Result<Term> {
    upsert_tag(&mut *state.db.acquire().await?, namespace, name).await
}

pub async fn update_tag(
    state: &State,
    id: i64,
    name: Option<&str>,
    description: Option<Option<&str>>,
) -> sqlx::Result<Term> {
    let (set_description, description) = match description {
        Some(description) => (true, description),
        None => (false, None),
    };
    // Imported albums key their identity by source path, so renaming only
    // changes the display name. Other tags keep their key in step with the
    // name; imported people retain their folder identity in source_key.
    let tag_key = name.map(|name| format!("name:{}", name.to_lowercase()));
    sqlx::query_as!(
        Term,
        "UPDATE tags SET
           name=COALESCE($2,name),
           tag_key=CASE WHEN $3::text IS NOT NULL AND source_path IS NULL THEN $3::text ELSE tag_key END,
           description=CASE WHEN $4 THEN $5 ELSE description END
         WHERE id=$1
         RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
        id,
        name,
        tag_key.as_deref(),
        set_description,
        description
    )
    .fetch_one(&state.db)
    .await
}

pub async fn delete_tag(state: &State, id: i64) -> sqlx::Result<()> {
    let mut transaction = state.db.begin().await?;
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM tags WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *transaction)
        .await?;
    if existing.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    // Detach folder-derived references before removing the tag; assignments
    // and dependent rows cascade with the tag itself.
    for statement in [
        "UPDATE media SET person_id=NULL WHERE person_id=$1",
        "UPDATE media SET album_id=NULL WHERE album_id=$1",
        "UPDATE tags SET source_person_id=NULL WHERE source_person_id=$1",
    ] {
        sqlx::query(statement)
            .bind(id)
            .execute(&mut *transaction)
            .await?;
    }
    sqlx::query("DELETE FROM tags WHERE id=$1")
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}

pub fn normalize_description(input: &str) -> Option<&str> {
    let text = input.trim();
    (!text.contains('\0') && text.chars().count() <= 4000).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::tag_parts;

    #[test]
    fn normalizes_namespace_and_preserves_display_name() {
        assert_eq!(
            tag_parts("  PERSON_2::  Renée Example  "),
            Some(("person_2".into(), "Renée Example"))
        );
        assert_eq!(tag_parts("  Outdoor  "), Some((String::new(), "Outdoor")));
    }

    #[test]
    fn rejects_invalid_tags() {
        for input in [
            "",
            "person:: ",
            "person::a::b",
            "two words::Ada",
            "bad!::Ada",
            "a\nb",
        ] {
            assert_eq!(tag_parts(input), None, "{input:?}");
        }
    }

    #[test]
    fn enforces_namespace_and_unicode_name_limits() {
        let namespace = "a".repeat(32);
        let name = "é".repeat(120);
        assert!(tag_parts(&format!("{namespace}::{name}")).is_some());
        assert!(tag_parts(&format!("{namespace}a::{name}")).is_none());
        assert!(tag_parts(&format!("{namespace}::{name}é")).is_none());
    }
}
