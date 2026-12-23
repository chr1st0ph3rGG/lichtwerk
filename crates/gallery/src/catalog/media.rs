use super::{
    Cursor, Filter, KindFilter, Page, PageError, Target, add_filters, album_has_sites,
    album_in_site, get_tag,
};
use crate::{State, media::MediaKind};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, QueryBuilder};

#[derive(Serialize, Deserialize, FromRow)]
pub struct Asset {
    id: i64,
    name: String,
    kind: MediaKind,
    version: i64,
    person_id: Option<i64>,
    album_id: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ManualOrder {
    None,
    Tag,
    Site,
}

pub async fn media(
    state: &State,
    filter: Filter,
    cursor: Option<i64>,
) -> Result<Page<Asset>, PageError> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let anchor = if let Some(id) = filter.gallery.or(filter.album) {
        Some(get_tag(state, id).await?)
    } else {
        None
    };
    let mut site_order = None;
    let mut explicit_site = false;
    if filter.site.is_none()
        && let Some(tag) = anchor.as_ref()
        && tag.namespace == "album"
        && album_has_sites(state, tag.id).await?
    {
        return Err(sqlx::Error::RowNotFound.into());
    }
    if let Some(site) = filter.site {
        let Some(tag) = anchor.as_ref() else {
            return Err(sqlx::Error::RowNotFound.into());
        };
        if tag.namespace != "album" || !album_in_site(state, site, tag.id).await? {
            return Err(sqlx::Error::RowNotFound.into());
        }
        site_order = sqlx::query_scalar(
            "SELECT manual_order FROM site_album_orders WHERE site_id=$1 AND album_id=$2",
        )
        .bind(site)
        .bind(tag.id)
        .fetch_optional(&state.db)
        .await?;
        explicit_site = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tag_links WHERE owner_tag_id=$1 AND tag_id=$2)",
        )
        .bind(tag.id)
        .bind(site)
        .fetch_one(&state.db)
        .await?;
    }
    let manual_mode = if filter.site.is_some() {
        if site_order == Some(true) {
            ManualOrder::Site
        } else {
            ManualOrder::None
        }
    } else if anchor.as_ref().is_some_and(|tag| tag.manual_order) {
        ManualOrder::Tag
    } else {
        ManualOrder::None
    };
    let mut builder = QueryBuilder::new(
        "SELECT a.id,a.name,a.kind,a.version,a.person_id,a.album_id FROM media a",
    );
    if let Some(tag) = &anchor {
        builder
            .push(" JOIN media_tags g ON g.media_id=a.id AND g.tag_id=")
            .push_bind(tag.id);
    }
    if manual_mode == ManualOrder::Site
        && let (Some(site), Some(tag)) = (filter.site, anchor.as_ref())
    {
        builder
            .push(" LEFT JOIN site_album_positions sp ON sp.site_id=")
            .push_bind(site)
            .push(" AND sp.album_id=")
            .push_bind(tag.id)
            .push(" AND sp.media_id=a.id");
    }
    builder.push(" WHERE a.available");
    if filter.album.is_some() || anchor.as_ref().is_some_and(|tag| tag.namespace == "album") {
        builder.push(" AND a.kind='image'");
    }
    match filter.kind {
        Some(KindFilter::Known(kind)) => builder.push(" AND a.kind=").push_bind(kind),
        Some(KindFilter::Unknown(_)) => builder.push(" AND false"),
        None => &mut builder,
    };
    if let (Some(album), Some(gallery)) = (filter.album, filter.gallery)
        && album != gallery
    {
        builder
            .push(" AND a.id IN (SELECT media_id FROM media_tags WHERE tag_id=")
            .push_bind(album)
            .push(")");
    }
    if let Some(site) = filter.site
        && !explicit_site
    {
        builder
            .push(" AND EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=a.id AND st.tag_id=")
            .push_bind(site)
            .push(")");
    }
    add_filters(&mut builder, &filter, Target::Asset);
    if let Some(sort) = filter.sort {
        let key = if sort.by_name() {
            "filename_order"
        } else {
            "modified_ns"
        };
        if let Some(id) = cursor {
            // Resolve the sort key before comparing so a vanished anchor row
            // reports a stale cursor instead of turning the comparison NULL.
            let mut lookup =
                QueryBuilder::new("SELECT filename_order,modified_ns FROM media WHERE id=");
            lookup.push_bind(id);
            let row: Option<(Vec<u8>, i64)> =
                lookup.build_query_as().fetch_optional(&state.db).await?;
            let (filename_order, modified_ns) = row.ok_or(PageError::StaleCursor)?;
            builder
                .push(" AND (a.")
                .push(key)
                .push(",a.id) ")
                .push(sort.after())
                .push(" (");
            if sort.by_name() {
                builder.push_bind(filename_order);
            } else {
                builder.push_bind(modified_ns);
            }
            builder.push(",").push_bind(id).push(")");
        }
        let column = format!("a.{key}");
        sort.order(&mut builder, &[&column, "a.id"]);
    } else {
        match anchor.as_ref() {
            Some(tag) if tag.manual_order && manual_mode == ManualOrder::Tag => {
                if let Some(id) = cursor {
                    let mut lookup = QueryBuilder::new(
                        "SELECT COALESCE(c.position,9223372036854775807),b.filename_order,b.path
                         FROM media_tags c JOIN media b ON b.id=c.media_id WHERE c.tag_id=",
                    );
                    lookup
                        .push_bind(tag.id)
                        .push(" AND c.media_id=")
                        .push_bind(id);
                    let row: Option<(i64, Vec<u8>, String)> =
                        lookup.build_query_as().fetch_optional(&state.db).await?;
                    let (position, filename_order, path) = row.ok_or(PageError::StaleCursor)?;
                    builder
                        .push(
                            " AND (COALESCE(g.position,9223372036854775807),a.filename_order,a.path COLLATE \"C\",a.id) > (",
                        )
                        .push_bind(position)
                        .push(",")
                        .push_bind(filename_order)
                        .push(",")
                        .push_bind(path)
                        .push(",")
                        .push_bind(id)
                        .push(")");
                }
                builder.push(
                    " ORDER BY g.position NULLS LAST,a.filename_order,a.path COLLATE \"C\",a.id",
                );
            }
            Some(tag) if tag.namespace == "album" && manual_mode == ManualOrder::Site => {
                let site = filter.site.ok_or(PageError::StaleCursor)?;
                if let Some(id) = cursor {
                    let mut lookup = QueryBuilder::new(
                        "SELECT COALESCE(sp.position,9223372036854775807),m.filename_order,m.path
                         FROM site_album_positions sp JOIN media m ON m.id=sp.media_id
                         WHERE sp.site_id=",
                    );
                    lookup
                        .push_bind(site)
                        .push(" AND sp.album_id=")
                        .push_bind(tag.id)
                        .push(" AND sp.media_id=")
                        .push_bind(id);
                    let row: Option<(i64, Vec<u8>, String)> =
                        lookup.build_query_as().fetch_optional(&state.db).await?;
                    let (position, filename_order, path) = row.ok_or(PageError::StaleCursor)?;
                    builder
                        .push(
                            " AND (COALESCE(sp.position,9223372036854775807),a.filename_order,a.path COLLATE \"C\",a.id) > (",
                        )
                        .push_bind(position)
                        .push(",")
                        .push_bind(filename_order)
                        .push(",")
                        .push_bind(path)
                        .push(",")
                        .push_bind(id)
                        .push(")");
                }
                builder.push(
                    " ORDER BY sp.position NULLS LAST,a.filename_order,a.path COLLATE \"C\",a.id",
                );
            }
            Some(tag) if tag.namespace == "album" => {
                if let Some(id) = cursor {
                    let mut lookup =
                        QueryBuilder::new("SELECT filename_order,path FROM media WHERE id=");
                    lookup.push_bind(id);
                    let row: Option<(Vec<u8>, String)> =
                        lookup.build_query_as().fetch_optional(&state.db).await?;
                    let (filename_order, path) = row.ok_or(PageError::StaleCursor)?;
                    builder
                        .push(" AND (a.filename_order,a.path COLLATE \"C\",a.id) > (")
                        .push_bind(filename_order)
                        .push(",")
                        .push_bind(path)
                        .push(",")
                        .push_bind(id)
                        .push(")");
                }
                builder.push(" ORDER BY a.filename_order,a.path COLLATE \"C\",a.id");
            }
            _ => {
                if let Some(id) = cursor {
                    builder.push(" AND a.id<").push_bind(id);
                }
                builder.push(" ORDER BY a.id DESC");
            }
        }
    }
    builder.push(" LIMIT ").push_bind(i64::from(limit + 1));
    let mut items: Vec<Asset> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Media(item.id))
    } else {
        None
    };
    Ok(Page { items, next })
}
