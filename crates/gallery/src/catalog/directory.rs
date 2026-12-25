use super::{Cursor, Filter, Page, PageError, Sort, name_sort_key, pattern, push_album_cards};
use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, QueryBuilder};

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

pub async fn directory(state: &State, filter: Filter) -> Result<Page<DirectoryEntry>, PageError> {
    let cursor = match filter.cursor {
        Some(cursor @ (Cursor::Tag(_) | Cursor::Album(_) | Cursor::SiteAlbum(..))) => Some(cursor),
        Some(_) => return Err(PageError::StaleCursor),
        None => None,
    };
    let album_scope = matches!(filter.scope.as_deref(), None | Some("") | Some("album"))
        && matches!(filter.namespace.as_deref(), None | Some("album"));
    if album_scope {
        directory_albums(state, &filter, cursor).await
    } else {
        directory_tags(state, &filter, cursor).await
    }
}

/// Splits a directory cursor into its tag id and the Site tie-breaker used by
/// the album card ordering.
fn directory_cursor(cursor: Option<Cursor>) -> (Option<i64>, i64) {
    match cursor {
        Some(Cursor::Tag(id) | Cursor::Album(id)) => (Some(id), 0),
        Some(Cursor::SiteAlbum(site, id)) => (Some(id), site),
        _ => (None, 0),
    }
}

/// Confirms that an empty name-sorted page ended because there are no more
/// rows, not because the cursor's tag row disappeared.
async fn ensure_tag_cursor(
    state: &State,
    cursor_id: Option<i64>,
    sort: Sort,
    empty: bool,
) -> Result<(), PageError> {
    if empty
        && sort.by_name()
        && let Some(id) = cursor_id
    {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tags WHERE id=$1)")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
        if !exists {
            return Err(PageError::StaleCursor);
        }
    }
    Ok(())
}

async fn directory_albums(
    state: &State,
    filter: &Filter,
    cursor: Option<Cursor>,
) -> Result<Page<DirectoryEntry>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let name_key = name_sort_key(filter.sort.is_some());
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
                e.manual_order,e.is_album",
    );
    if sort.by_name() {
        builder.push(",").push(name_key).push(" AS sort_key");
    }
    builder.push(" FROM entries e WHERE true");
    if let Some(query) = filter.q.as_deref().filter(|query| !query.trim().is_empty()) {
        let needle = pattern(query);
        builder
            .push(" AND (e.name ILIKE ")
            .push_bind(needle.clone())
            .push(" OR e.namespace||'::'||e.name ILIKE ")
            .push_bind(needle)
            .push(")");
    }
    let (cursor_id, cursor_site) = directory_cursor(cursor);
    if let Some(id) = cursor_id {
        if sort.by_name() {
            builder
                .push(" AND (")
                .push(name_key)
                .push(",e.id,COALESCE(e.site_id,0)::bigint) ")
                .push(sort.after())
                .push(" (SELECT ")
                .push(name_key)
                .push(",id,")
                .push_bind(cursor_site)
                .push("::bigint FROM tags WHERE id=")
                .push_bind(id)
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
    if sort.by_name() {
        sort.order(
            &mut builder,
            &[name_key, "e.id", "COALESCE(e.site_id,0)::bigint"],
        );
    } else {
        sort.order(&mut builder, &["e.id", "COALESCE(e.site_id,0)::bigint"]);
    }
    builder.push(" LIMIT ").push_bind(limit + 1).push(
        ") SELECT c.id,c.site_id,c.site_name,c.name,c.namespace,c.description,c.source_path,
                     c.manual_order,
                     CASE WHEN c.is_album THEN tc.image_count END AS media_count,
                     CASE WHEN c.namespace='person' THEN tc.album_count END AS album_count,
                     CASE WHEN c.namespace='person' THEN tc.video_count END AS video_count,
                     CASE WHEN c.namespace='person' THEN tc.image_count END AS image_count
              FROM page c JOIN tags tc ON tc.id=c.id",
    );
    if sort.by_name() {
        sort.order(
            &mut builder,
            &["c.sort_key", "c.id", "COALESCE(c.site_id,0)::bigint"],
        );
    } else {
        sort.order(&mut builder, &["c.id", "COALESCE(c.site_id,0)::bigint"]);
    }
    let mut items: Vec<DirectoryEntry> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    ensure_tag_cursor(state, cursor_id, sort, items.is_empty()).await?;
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
    filter: &Filter,
    cursor: Option<Cursor>,
) -> Result<Page<DirectoryEntry>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let name_key = name_sort_key(filter.sort.is_some());
    let mut builder = QueryBuilder::new(
        "WITH page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,
                  source_path,manual_order",
    );
    if sort.by_name() {
        builder.push(",").push(name_key).push(" AS sort_key");
    }
    builder.push(" FROM tags WHERE true");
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
    let (cursor_id, _) = directory_cursor(cursor);
    if let Some(id) = cursor_id {
        if sort.by_name() {
            builder
                .push(" AND (")
                .push(name_key)
                .push(",id) ")
                .push(sort.after())
                .push(" (SELECT ")
                .push(name_key)
                .push(",id FROM tags WHERE id=")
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
        sort.order(&mut builder, &[name_key, "id"]);
    } else {
        sort.order(&mut builder, &["id"]);
    }
    builder.push(" LIMIT ").push_bind(limit + 1).push(
        ") SELECT c.id,NULL::bigint AS site_id,NULL::text AS site_name,c.name,c.namespace,
                     c.description,c.source_path,c.manual_order,NULL::bigint AS media_count,
                     CASE WHEN c.namespace='person' THEN t.album_count END AS album_count,
                     CASE WHEN c.namespace='person' THEN t.video_count END AS video_count,
                     CASE WHEN c.namespace='person' THEN t.image_count END AS image_count
              FROM page c JOIN tags t ON t.id=c.id",
    );
    if sort.by_name() {
        sort.order(&mut builder, &["c.sort_key", "c.id"]);
    } else {
        sort.order(&mut builder, &["c.id"]);
    }
    let mut items: Vec<DirectoryEntry> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    ensure_tag_cursor(state, cursor_id, sort, items.is_empty()).await?;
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
    upsert_scoped_tag(connection, namespace, name, None).await
}

pub(super) async fn upsert_scoped_tag(
    connection: &mut PgConnection,
    namespace: &str,
    name: &str,
    site: Option<i64>,
) -> sqlx::Result<Term> {
    sqlx::query_as(
        "INSERT INTO tags(namespace,name,tag_key,site_id) VALUES($1,$2,$3,$4)
         ON CONFLICT(namespace,site_id,tag_key) DO UPDATE SET tag_key=excluded.tag_key
         RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
    )
    .bind(namespace)
    .bind(name)
    .bind(format!("name:{}", name.to_lowercase()))
    .bind(site)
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
