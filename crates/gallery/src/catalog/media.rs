use super::{Cursor, Filter, KindFilter, Page, PageError, Sort, Target, add_filters, get_tag};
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

/// Ordering applied by the media list: an explicit sort, one of the anchored
/// orderings, or the default newest-id-first order.
#[derive(Clone, Copy)]
enum MediaOrder {
    Sorted(Sort),
    Manual { tag_id: i64 },
    Album,
    Default,
}

pub async fn media(state: &State, filter: Filter) -> Result<Page<Asset>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    let cursor = match filter.cursor {
        Some(Cursor::Media(id)) => Some(id),
        Some(_) => return Err(PageError::StaleCursor),
        None => None,
    };
    let anchor = if let Some(id) = filter.gallery.or(filter.album) {
        Some(get_tag(state, id).await?)
    } else {
        None
    };
    let mut builder = QueryBuilder::new(
        "SELECT a.id,a.name,a.kind,a.version,a.person_id,a.album_id FROM media a",
    );
    if let Some(tag) = &anchor {
        builder
            .push(" JOIN media_tag_assignments g ON g.media_id=a.id AND g.tag_id=")
            .push_bind(tag.id);
    }
    builder.push(" WHERE a.available");
    if filter.album.is_some() || anchor.as_ref().is_some_and(|tag| tag.namespace == "album") {
        builder.push(" AND a.kind='image'");
    }
    match &filter.kind {
        Some(KindFilter::Known(kind)) => builder.push(" AND a.kind=").push_bind(*kind),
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
    add_filters(&mut builder, &filter, Target::Asset);

    let order = match (filter.sort, anchor.as_ref()) {
        (Some(sort), _) => MediaOrder::Sorted(sort),
        (None, Some(tag)) if tag.manual_order => MediaOrder::Manual { tag_id: tag.id },
        (None, Some(tag)) if tag.namespace == "album" => MediaOrder::Album,
        (None, _) => MediaOrder::Default,
    };
    match order {
        MediaOrder::Sorted(sort) => {
            let (key, qualified) = if sort.by_name() {
                ("filename_order", "a.filename_order")
            } else {
                ("modified_ns", "a.modified_ns")
            };
            if let Some(id) = cursor {
                // Compare against the anchor row inside the page query; only
                // an empty page checks whether the anchor still exists.
                builder
                    .push(" AND (")
                    .push(qualified)
                    .push(",a.id) ")
                    .push(sort.after())
                    .push(" (SELECT ")
                    .push(key)
                    .push(",id FROM media WHERE id=")
                    .push_bind(id)
                    .push(")");
            }
            sort.order(&mut builder, &[qualified, "a.id"]);
        }
        MediaOrder::Manual { tag_id } => {
            if let Some(id) = cursor {
                builder
                    .push(
                        r#" AND (COALESCE(g.position,9223372036854775807),a.filename_order,
                         a.path COLLATE "C",a.id) > (SELECT COALESCE(c.position,
                         9223372036854775807),b.filename_order,b.path COLLATE "C",b.id
                         FROM media_tag_assignments c JOIN media b ON b.id=c.media_id
                         WHERE c.tag_id="#,
                    )
                    .push_bind(tag_id)
                    .push(" AND c.media_id=")
                    .push_bind(id)
                    .push(")");
            }
            builder
                .push(" ORDER BY g.position NULLS LAST,a.filename_order,a.path COLLATE \"C\",a.id");
        }
        MediaOrder::Album => {
            if let Some(id) = cursor {
                builder
                    .push(
                        r#" AND (a.filename_order,a.path COLLATE "C",a.id) >
                         (SELECT filename_order,path COLLATE "C",id FROM media WHERE id="#,
                    )
                    .push_bind(id)
                    .push(")");
            }
            builder.push(" ORDER BY a.filename_order,a.path COLLATE \"C\",a.id");
        }
        MediaOrder::Default => {
            if let Some(id) = cursor {
                builder.push(" AND a.id<").push_bind(id);
            }
            builder.push(" ORDER BY a.id DESC");
        }
    }
    builder.push(" LIMIT ").push_bind(limit + 1);
    let mut items: Vec<Asset> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    if items.is_empty()
        && let Some(id) = cursor
    {
        let anchor_exists = match order {
            MediaOrder::Sorted(_) | MediaOrder::Album => {
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM media WHERE id=$1)")
                    .bind(id)
                    .fetch_one(&state.db)
                    .await?
            }
            MediaOrder::Manual { tag_id } => {
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM media_tag_assignments c
                     JOIN media b ON b.id=c.media_id
                     WHERE c.tag_id=$1 AND c.media_id=$2)",
                )
                .bind(tag_id)
                .bind(id)
                .fetch_one(&state.db)
                .await?
            }
            MediaOrder::Default => true,
        };
        if !anchor_exists {
            return Err(PageError::StaleCursor);
        }
    }
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Media(item.id))
    } else {
        None
    };
    Ok(Page { items, next })
}
