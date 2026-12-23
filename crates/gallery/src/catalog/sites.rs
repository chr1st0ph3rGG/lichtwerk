use super::{
    ALBUM_CARD_COUNT, Album, Cursor, Filter, Page, PageError, Sort, Target, Term,
    add_common_filters, pattern, push_album_cards,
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

const SITE_COUNTS: &str = "), explicit AS (
  SELECT p.id AS site_id, l.owner_tag_id AS album_id
  FROM page p
  JOIN tag_links l ON l.tag_id=p.id
  JOIN tags a ON a.id=l.owner_tag_id AND a.namespace='album'
  WHERE EXISTS (
    SELECT 1 FROM media_tags ph JOIN media pm ON pm.id=ph.media_id
    WHERE ph.tag_id=a.id AND pm.available AND pm.kind='image'
  )
), counts AS (
  SELECT site_id, count(*)::bigint AS album_count
  FROM (
    SELECT c.site_id, c.album_id
    FROM site_album_counts c
    JOIN page p ON p.id=c.site_id
    WHERE c.media_count>0
    UNION
    SELECT site_id, album_id FROM explicit
  ) memberships
  GROUP BY site_id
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
        .push(SITE_COUNTS)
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
    let mut items: Vec<SiteEntry> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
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
        .push(SITE_COUNTS)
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
                "SELECT max(m.modified_ns) FROM tags a
                 JOIN tags s ON s.id=$2 AND s.namespace='site'
                 JOIN media_tags r ON r.tag_id=a.id
                 JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
                 WHERE a.id=$1 AND a.namespace='album'
                   AND (
                     EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=a.id AND l.tag_id=s.id)
                     OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=s.id)
                   )",
            )
            .bind(id)
            .bind(site_id)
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
        Some(_) => "ld.latest",
        None => "NULL::bigint",
    };
    let mut builder = QueryBuilder::new("WITH ");
    push_album_cards(&mut builder, filter.person, Some(site_id), false);
    if by_date {
        builder
            .push(
                ", logical_dates AS MATERIALIZED (
                   SELECT la.site_id, la.album_id, max(m.modified_ns) AS latest
                   FROM logical_albums la
                   JOIN media_tags r ON r.tag_id=la.album_id
                   JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
                   WHERE la.site_id=",
            )
            .push_bind(site_id)
            .push(
                " AND (
                     EXISTS (SELECT 1 FROM tag_links l
                             WHERE l.owner_tag_id=la.album_id AND l.tag_id=la.site_id)
                     OR EXISTS (SELECT 1 FROM media_tags st
                                WHERE st.media_id=m.id AND st.tag_id=la.site_id)
                   )
                   GROUP BY la.site_id, la.album_id
                 )",
            );
    }
    builder.push(
        ", page AS (
           SELECT c.site_id,a.id,a.name,p.name AS person_name,a.source_path,
                  COALESCE(a.description,a.lua_description) AS description,",
    );
    builder.push(key_expr).push(
        " AS sort_key
           FROM cards c
           JOIN tags a ON a.id=c.album_id AND a.namespace='album'
           LEFT JOIN tags p ON p.id=a.source_person_id",
    );
    if by_date {
        builder
            .push(" LEFT JOIN logical_dates ld ON ld.site_id=c.site_id AND ld.album_id=c.album_id");
    }
    builder.push(" WHERE true");
    add_common_filters(&mut builder, &filter, Target::Album);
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
        sort.order(&mut builder, &["sort_key", "a.id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder
        .push(" LIMIT ")
        .push_bind(i64::from(limit + 1))
        .push(
            ") SELECT c.id,c.name,c.person_name,c.source_path,c.description,c.site_id,
                    s.name AS site_name,",
        )
        .push(ALBUM_CARD_COUNT)
        .push(" AS media_count,NULL::jsonb AS video FROM page c JOIN tags s ON s.id=c.site_id");
    if let Some(sort) = sort {
        sort.order(&mut builder, &["c.sort_key", "c.id"]);
    } else {
        builder.push(" ORDER BY c.id DESC");
    }
    builder.push(" LIMIT ").push_bind(i64::from(limit + 1));
    let mut items: Vec<Album> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Album(item.id()))
    } else {
        None
    };
    Ok(Page { items, next })
}
