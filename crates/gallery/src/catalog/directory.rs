use super::{Cursor, Filter, Page, PageError, Sort, albums::ALBUM_PHOTOS, pattern};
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

pub async fn directory(
    state: &State,
    filter: Filter,
    cursor: Option<i64>,
) -> Result<Page<DirectoryEntry>, PageError> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let mut builder = QueryBuilder::new(
        "WITH page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags WHERE true",
    );
    match filter.scope.as_deref() {
        Some("person") => builder.push(" AND namespace='person'"),
        Some("album") => builder.push(" AND namespace='album'"),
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
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let name_order = match filter.sort {
        None => "name",
        Some(_) => "lower(name)",
    };
    if let Some(id) = cursor {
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
    builder.push(" LIMIT ").push_bind(i64::from(limit + 1));
    builder
        .push(
            "), person_media_counts AS (
               SELECT r.tag_id,
                      count(*) FILTER (WHERE m.kind='video') AS videos,
                      count(*) FILTER (WHERE m.kind='image') AS images
               FROM page p JOIN media_tags r ON r.tag_id=p.id
               JOIN media m ON m.id=r.media_id
               WHERE p.namespace='person' AND m.available
               GROUP BY r.tag_id
             ) SELECT a.*, CASE WHEN a.namespace='album' THEN (",
        )
        .push("SELECT count(*) ")
        .push(ALBUM_PHOTOS)
        .push("a.id")
        .push(
            ") END AS media_count,
             CASE WHEN a.namespace='person' THEN (
               SELECT count(*) FROM tag_links r JOIN tags t ON t.id=r.owner_tag_id
               WHERE r.tag_id=a.id AND t.namespace='album' AND EXISTS (SELECT 1 ",
        )
        .push(ALBUM_PHOTOS)
        .push(
            "t.id)) END AS album_count,
             CASE WHEN a.namespace='person' THEN COALESCE(c.videos,0) END AS video_count,
             CASE WHEN a.namespace='person' THEN COALESCE(c.images,0) END AS image_count
             FROM page a LEFT JOIN person_media_counts c ON c.tag_id=a.id",
        );
    if sort.by_name() {
        let name_order = if filter.sort.is_none() {
            "a.name"
        } else {
            "lower(a.name)"
        };
        sort.order(&mut builder, &[name_order, "a.id"]);
    } else {
        sort.order(&mut builder, &["a.id"]);
    }
    let mut items: Vec<DirectoryEntry> = builder.build_query_as().fetch_all(&state.db).await?;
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

pub async fn rename_tag(state: &State, id: i64, name: &str) -> sqlx::Result<Term> {
    let mut transaction = state.db.begin().await?;
    let source: Option<Option<String>> =
        sqlx::query_scalar("SELECT source_path FROM tags WHERE id=$1")
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await?;
    let Some(source_path) = source else {
        return Err(sqlx::Error::RowNotFound);
    };
    // Imported albums key their identity by source path, so renaming only
    // changes the display name. Other tags keep their key in step with the
    // name; imported people retain their folder identity in source_key.
    let term = if source_path.is_some() {
        sqlx::query_as::<_, Term>(
            "UPDATE tags SET name=$2 WHERE id=$1
             RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
        )
        .bind(id)
        .bind(name)
        .fetch_one(&mut *transaction)
        .await?
    } else {
        sqlx::query_as::<_, Term>(
            "UPDATE tags SET name=$2,tag_key=$3 WHERE id=$1
             RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
        )
        .bind(id)
        .bind(name)
        .bind(format!("name:{}", name.to_lowercase()))
        .fetch_one(&mut *transaction)
        .await?
    };
    transaction.commit().await?;
    Ok(term)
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

pub async fn describe(state: &State, id: i64, description: Option<&str>) -> sqlx::Result<Term> {
    sqlx::query_as!(
        Term,
        "UPDATE tags SET description=$2 WHERE id=$1
         RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
        id,
        description
    )
    .fetch_one(&state.db)
    .await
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
