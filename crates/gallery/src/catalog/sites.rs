use super::{
    Album, Cursor, Filter, Page, PageError, Sort, Target, Term, add_filters, albums::ALBUM_PHOTOS,
    pattern,
};
use crate::State;
use serde::Serialize;
use sqlx::{FromRow, QueryBuilder};

#[derive(Serialize, FromRow)]
pub struct SiteEntry {
    #[serde(flatten)]
    #[sqlx(flatten)]
    tag: Term,
    album_count: i64,
}

enum AnchorKey {
    Name(String),
    Date(i64),
}

const SITE_MEMBERSHIP: &str = "), membership AS (
  SELECT p.id AS site_id, a.id AS album_id
  FROM page p
  JOIN tag_links l ON l.tag_id=p.id
  JOIN tags a ON a.id=l.owner_tag_id AND a.namespace='album'
  WHERE EXISTS (
    SELECT 1 FROM media_tags ph JOIN media pm ON pm.id=ph.media_id
    WHERE ph.tag_id=a.id AND pm.available AND pm.kind='image'
  )
  UNION
  SELECT p.id, ar.tag_id
  FROM page p
  JOIN media_tags sr ON sr.tag_id=p.id
  JOIN media m ON m.id=sr.media_id AND m.available AND m.kind='image'
  JOIN media_tags ar ON ar.media_id=m.id
  JOIN tags a ON a.id=ar.tag_id AND a.namespace='album'
  WHERE EXISTS (
    SELECT 1 FROM media_tags ph JOIN media pm ON pm.id=ph.media_id
    WHERE ph.tag_id=a.id AND pm.available AND pm.kind='image'
  )
), counts AS (
  SELECT site_id, count(*)::bigint AS album_count
  FROM membership GROUP BY site_id
)";

pub async fn sites(
    state: &State,
    filter: Filter,
    cursor: Option<i64>,
) -> Result<Page<SiteEntry>, PageError> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let name_order = match filter.sort {
        None => "name",
        Some(_) => "lower(name)",
    };
    let mut builder = QueryBuilder::new(
        "WITH page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,
                  source_path,manual_order
           FROM tags WHERE namespace='site'",
    );
    if let Some(query) = filter.q.as_deref().filter(|query| !query.trim().is_empty()) {
        let needle = pattern(query);
        builder
            .push(" AND (name ILIKE ")
            .push_bind(needle.clone())
            .push(" OR 'site::'||name ILIKE ")
            .push_bind(needle)
            .push(")");
    }
    if let Some(id) = cursor {
        if sort.by_name() {
            let mut lookup = QueryBuilder::new("SELECT ");
            lookup
                .push(name_order)
                .push(" FROM tags WHERE id=")
                .push_bind(id)
                .push(" AND namespace='site'");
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
        .push(SITE_MEMBERSHIP)
        .push(
            " SELECT p.id,p.name,p.namespace,p.description,p.source_path,p.manual_order,
                    COALESCE(c.album_count,0)::bigint AS album_count
             FROM page p LEFT JOIN counts c ON c.site_id=p.id",
        );
    if sort.by_name() {
        let order = if filter.sort.is_none() {
            "p.name"
        } else {
            "lower(p.name)"
        };
        sort.order(&mut builder, &[order, "p.id"]);
    } else {
        sort.order(&mut builder, &["p.id"]);
    }
    let mut items: Vec<SiteEntry> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Site(item.tag.id))
    } else {
        None
    };
    Ok(Page { items, next })
}

pub async fn site(state: &State, id: i64) -> sqlx::Result<SiteEntry> {
    let mut builder = QueryBuilder::new(
        "WITH page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,
                  source_path,manual_order
           FROM tags WHERE id=",
    );
    builder
        .push_bind(id)
        .push(" AND namespace='site'")
        .push(SITE_MEMBERSHIP)
        .push(
            " SELECT p.id,p.name,p.namespace,p.description,p.source_path,p.manual_order,
                    COALESCE(c.album_count,0)::bigint AS album_count
             FROM page p LEFT JOIN counts c ON c.site_id=p.id",
        );
    builder
        .build_query_as()
        .fetch_optional(&state.db)
        .await?
        .ok_or(sqlx::Error::RowNotFound)
}

pub async fn site_albums(
    state: &State,
    site_id: i64,
    filter: Filter,
    cursor: Option<i64>,
) -> Result<Page<Album>, PageError> {
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT id FROM tags WHERE id=$1 AND namespace='site'")
            .bind(site_id)
            .fetch_optional(&state.db)
            .await?;
    if exists.is_none() {
        return Err(sqlx::Error::RowNotFound.into());
    }
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let sort = filter.sort;
    let by_date = sort.is_some_and(|sort| !sort.by_name());
    let anchor = match (sort, cursor) {
        (Some(sort), Some(id)) if sort.by_name() => {
            let key: Option<String> = sqlx::query_scalar(
                "SELECT lower(name) FROM tags WHERE id=$1 AND namespace='album'",
            )
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
            Some((AnchorKey::Name(key.ok_or(PageError::StaleCursor)?), id))
        }
        (Some(_), Some(id)) => {
            let key: Option<Option<i64>> = sqlx::query_scalar(
                "SELECT max(m.modified_ns) FROM media_tags r JOIN media m ON m.id=r.media_id
                 WHERE r.tag_id=$1 AND m.available AND m.kind='image'",
            )
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
            Some((
                AnchorKey::Date(key.flatten().ok_or(PageError::StaleCursor)?),
                id,
            ))
        }
        _ => None,
    };
    let key_expr = match sort {
        Some(sort) if sort.by_name() => "lower(a.name)",
        Some(_) => "d.latest",
        None => "NULL::bigint",
    };
    let mut builder = QueryBuilder::new("WITH site AS (SELECT id FROM tags WHERE id=");
    builder.push_bind(site_id).push(
        " AND namespace='site'), membership AS (
               SELECT l.owner_tag_id AS album_id
               FROM site s
               JOIN tag_links l ON l.tag_id=s.id
               JOIN tags a ON a.id=l.owner_tag_id AND a.namespace='album'
               WHERE EXISTS (
                 SELECT 1 FROM media_tags ph JOIN media pm ON pm.id=ph.media_id
                 WHERE ph.tag_id=a.id AND pm.available AND pm.kind='image'
               )
               UNION
               SELECT ar.tag_id
               FROM site s
               JOIN media_tags sr ON sr.tag_id=s.id
               JOIN media m ON m.id=sr.media_id AND m.available AND m.kind='image'
               JOIN media_tags ar ON ar.media_id=m.id
               JOIN tags a ON a.id=ar.tag_id AND a.namespace='album'
               WHERE EXISTS (
                 SELECT 1 FROM media_tags ph JOIN media pm ON pm.id=ph.media_id
                 WHERE ph.tag_id=a.id AND pm.available AND pm.kind='image'
               )
             )",
    );
    if by_date {
        builder.push(
            ", dates AS MATERIALIZED (
               SELECT a.id, max(m.modified_ns) AS latest
               FROM tags a JOIN membership mem ON mem.album_id=a.id
               JOIN media_tags r ON r.tag_id=a.id JOIN media m ON m.id=r.media_id
               WHERE a.namespace='album' AND m.available AND m.kind='image'
               GROUP BY a.id
             )",
        );
    }
    builder
        .push(
            ", page AS (
               SELECT a.id,a.name,p.name AS person_name,a.source_path,
                      COALESCE(a.description,a.lua_description) AS description, ",
        )
        .push(key_expr)
        .push(
            " AS sort_key FROM tags a LEFT JOIN tags p ON p.id=a.source_person_id
             JOIN membership mem ON mem.album_id=a.id",
        );
    if by_date {
        builder.push(" JOIN dates d ON d.id=a.id");
    }
    builder.push(" WHERE a.namespace='album'");
    add_filters(&mut builder, &filter, Target::Album);
    match (sort, anchor) {
        (Some(sort), Some((anchor, id))) => {
            builder
                .push(" AND (")
                .push(key_expr)
                .push(",a.id) ")
                .push(sort.after())
                .push(" (");
            match anchor {
                AnchorKey::Name(value) => {
                    builder.push_bind(value);
                }
                AnchorKey::Date(value) => {
                    builder.push_bind(value);
                }
            }
            builder.push(",").push_bind(id).push(")");
        }
        (None, _) => {
            if let Some(id) = cursor {
                builder.push(" AND a.id<").push_bind(id);
            }
        }
        _ => {}
    }
    if let Some(sort) = sort {
        sort.order(&mut builder, &[key_expr, "a.id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder
        .push(" LIMIT ")
        .push_bind(i64::from(limit + 1))
        .push(
            ") SELECT p.id,p.name,p.person_name,p.source_path,p.description,
                    (SELECT count(*) ",
        )
        .push(ALBUM_PHOTOS)
        .push("p.id) AS media_count, NULL::jsonb AS video FROM page p");
    if let Some(sort) = sort {
        sort.order(&mut builder, &["p.sort_key", "p.id"]);
    } else {
        builder.push(" ORDER BY p.sort_key DESC,p.id DESC");
    }
    let mut items: Vec<Album> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Album(item.id()))
    } else {
        None
    };
    Ok(Page { items, next })
}
