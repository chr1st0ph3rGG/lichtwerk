use super::{
    Album, Cursor, Filter, Page, PageError, Sort, Target, Term, add_common_filters,
    albums::album_anchor_exists, albums::album_sort_keys, name_sort_key, pattern, push_album_cards,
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

pub async fn sites(state: &State, filter: Filter) -> Result<Page<SiteEntry>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    let cursor = match filter.cursor {
        Some(Cursor::Site(id)) => Some(id),
        Some(_) => return Err(PageError::StaleCursor),
        None => None,
    };
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let name_key = name_sort_key(filter.sort.is_some());
    let mut builder = QueryBuilder::new(
        "WITH page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,
                  source_path,manual_order,album_count",
    );
    if sort.by_name() {
        builder.push(",").push(name_key).push(" AS sort_key");
    }
    builder.push(" FROM tags WHERE namespace='site'");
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
            // The anchor row is read inside the page query; an empty page
            // below distinguishes a missing anchor from the end of the list.
            builder
                .push(" AND (")
                .push(name_key)
                .push(",id) ")
                .push(sort.after())
                .push(" (SELECT ")
                .push(name_key)
                .push(",id FROM tags WHERE id=")
                .push_bind(id)
                .push(" AND namespace='site')");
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
        ") SELECT p.id,p.name,p.namespace,p.description,p.source_path,p.manual_order,
                    p.album_count::bigint AS album_count
             FROM page p",
    );
    if sort.by_name() {
        sort.order(&mut builder, &["p.sort_key", "p.id"]);
    } else {
        sort.order(&mut builder, &["p.id"]);
    }
    let mut items: Vec<SiteEntry> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    if items.is_empty()
        && let Some(id) = cursor
        && sort.by_name()
    {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM tags WHERE id=$1 AND namespace='site')",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await?;
        if !exists {
            return Err(PageError::StaleCursor);
        }
    }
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
                  source_path,manual_order,album_count
           FROM tags WHERE id=",
    );
    builder.push_bind(id).push(" AND namespace='site'").push(
        ") SELECT p.id,p.name,p.namespace,p.description,p.source_path,p.manual_order,
                    p.album_count::bigint AS album_count
             FROM page p",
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
) -> Result<Page<Album>, PageError> {
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT id FROM tags WHERE id=$1 AND namespace='site'")
            .bind(site_id)
            .fetch_optional(&state.db)
            .await?;
    if exists.is_none() {
        return Err(sqlx::Error::RowNotFound.into());
    }
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    let cursor = match filter.cursor {
        Some(Cursor::Album(id)) => Some(id),
        Some(_) => return Err(PageError::StaleCursor),
        None => None,
    };
    let sort = filter.sort;
    let keys = album_sort_keys(sort);
    let mut builder = QueryBuilder::new("WITH ");
    push_album_cards(&mut builder, filter.person, Some(site_id), false);
    if sort.is_some()
        && let Some(id) = cursor
    {
        builder
            .push(", anchor AS (SELECT ")
            .push(keys.card)
            .push(" AS sort_key,a.id FROM tags a WHERE a.id=")
            .push_bind(id)
            .push(" AND a.namespace='album' AND a.site_id=")
            .push_bind(site_id)
            .push(")");
    }
    builder.push(
        r#"
            SELECT a.id,a.name,p.name AS person_name,a.source_path,
                   COALESCE(a.description,a.lua_description) AS description,c.site_id,
                   s.name AS site_name,a.image_count AS media_count,NULL::jsonb AS video
            FROM cards c
            JOIN tags a ON a.id=c.album_id AND a.namespace='album'
            LEFT JOIN tags p ON p.id=a.source_person_id
            JOIN tags s ON s.id=c.site_id WHERE true"#,
    );
    add_common_filters(&mut builder, &filter, Target::Album);
    match (sort, cursor) {
        (Some(sort), Some(_)) => {
            builder
                .push(" AND (")
                .push(keys.card)
                .push(",a.id) ")
                .push(sort.after())
                .push(" (SELECT sort_key,id FROM anchor)");
        }
        (None, Some(id)) => {
            builder.push(" AND a.id<").push_bind(id);
        }
        _ => {}
    }
    if let Some(sort) = sort {
        sort.order(&mut builder, &[keys.card, "a.id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1);
    let mut items: Vec<Album> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    if items.is_empty()
        && let (Some(sort), Some(id)) = (sort, cursor)
        && !album_anchor_exists(state, sort, id, Some(site_id)).await?
    {
        return Err(PageError::StaleCursor);
    }
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Album(item.id()))
    } else {
        None
    };
    Ok(Page { items, next })
}
