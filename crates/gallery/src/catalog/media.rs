use super::{Cursor, Filter, KindFilter, Page, Target, add_filters, get_tag};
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

pub async fn media(
    state: &State,
    filter: Filter,
    before: Option<i64>,
) -> sqlx::Result<Page<Asset>> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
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
            .push(" JOIN media_tags g ON g.media_id=a.id AND g.tag_id=")
            .push_bind(tag.id);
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
    add_filters(&mut builder, &filter, Target::Asset);
    if let Some(sort) = filter.sort {
        let key = if sort.by_name() {
            "filename_order"
        } else {
            "modified_ns"
        };
        if let Some(before) = before {
            builder
                .push(" AND (a.")
                .push(key)
                .push(",a.id) ")
                .push(sort.after())
                .push(" (SELECT ")
                .push(key)
                .push(",id FROM media WHERE id=")
                .push_bind(before)
                .push(")");
        }
        let column = format!("a.{key}");
        sort.order(&mut builder, &[&column, "a.id"]);
    } else {
        match anchor {
            Some(tag) if tag.manual_order => {
                if let Some(before) = before {
                    builder.push(" AND (COALESCE(g.position,9223372036854775807),a.filename_order,a.path COLLATE \"C\",a.id) >
                    (SELECT COALESCE(c.position,9223372036854775807),b.filename_order,b.path COLLATE \"C\",b.id
                     FROM media b JOIN media_tags c ON c.media_id=b.id WHERE c.tag_id=")
                    .push_bind(tag.id).push(" AND b.id=").push_bind(before).push(")");
                }
                builder.push(
                    " ORDER BY g.position NULLS LAST,a.filename_order,a.path COLLATE \"C\",a.id",
                );
            }
            Some(tag) if tag.namespace == "album" => {
                if let Some(before) = before {
                    builder
                        .push(
                            " AND (a.filename_order,a.path COLLATE \"C\",a.id) >
                    (SELECT filename_order,path COLLATE \"C\",id FROM media WHERE id=",
                        )
                        .push_bind(before)
                        .push(")");
                }
                builder.push(" ORDER BY a.filename_order,a.path COLLATE \"C\",a.id");
            }
            _ => {
                if let Some(before) = before {
                    builder.push(" AND a.id<").push_bind(before);
                }
                builder.push(" ORDER BY a.id DESC");
            }
        }
    }
    builder.push(" LIMIT ").push_bind(i64::from(limit + 1));
    let mut items: Vec<Asset> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| Cursor::Media(item.id))
    } else {
        None
    };
    Ok(Page { items, next })
}
