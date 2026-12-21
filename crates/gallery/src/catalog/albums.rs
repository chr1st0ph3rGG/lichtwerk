use super::{Asset, Cursor, Filter, Page, Sort, Target, add_filters};
use crate::State;
use serde::Serialize;
use sqlx::{FromRow, Postgres, QueryBuilder, types::Json};

#[derive(Serialize, FromRow)]
pub struct Album {
    id: i64,
    name: String,
    person_name: Option<String>,
    source_path: Option<String>,
    description: Option<String>,
    media_count: i64,
    video: Option<Json<Asset>>,
}

pub async fn albums(
    state: &State,
    filter: Filter,
    before: Option<Cursor>,
) -> sqlx::Result<Page<Album>> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    // Album cards and standalone video cards share one cursor stream: the
    // cursor kind says which row type the id addresses.
    let before = before.filter(|cursor| matches!(cursor, Cursor::Album(_) | Cursor::Video(_)));
    let mut builder = QueryBuilder::new("WITH ");
    let sort = filter.sort;
    let by_date = sort.is_some_and(|sort| !sort.by_name());
    let (album_key, video_key) = match sort {
        Some(sort) if sort.by_name() => ("lower(a.name)", "lower(a.name)"),
        Some(_) => ("d.latest", "a.modified_ns"),
        None => ("a.id", "a.id"),
    };
    if by_date {
        builder.push(
            "folder_dates AS MATERIALIZED (
               SELECT a.id, max(m.modified_ns) AS latest FROM tags a
               JOIN media_tags r ON r.tag_id=a.id JOIN media m ON m.id=r.media_id
               WHERE a.namespace='album' AND m.available AND m.kind='image'",
        );
        add_filters(&mut builder, &filter, Target::Album);
        builder.push(" GROUP BY a.id), ");
    }
    // The cursor CTE pins the row the caller last saw, resolved through the
    // same sort key and kind marker that the page comparison uses.
    if let (Some(_), Some(cursor)) = (sort, before) {
        let (table, key, is_video) = match cursor {
            Cursor::Video(_) => ("media", video_key, "true"),
            _ => ("tags", album_key, "false"),
        };
        builder
            .push("cursor AS (SELECT ")
            .push(key)
            .push(" AS sort_key,")
            .push(is_video)
            .push(" AS is_video,a.id FROM ")
            .push(table)
            .push(" a");
        if by_date && matches!(cursor, Cursor::Album(_)) {
            builder.push(" JOIN folder_dates d ON d.id=a.id");
        }
        builder
            .push(" WHERE a.id=")
            .push_bind(cursor.id())
            .push("), ");
    }
    builder
        .push(
            "page AS ((SELECT a.id,false AS is_video,a.name,p.name AS person_name,a.source_path,
                   COALESCE(a.description,a.lua_description) AS description,
                   NULL::jsonb AS video, ",
        )
        .push(album_key)
        .push(" AS sort_key FROM tags a LEFT JOIN tags p ON p.id=a.source_person_id");
    if by_date {
        builder.push(" JOIN folder_dates d ON d.id=a.id WHERE true");
    } else {
        builder
            .push(" WHERE a.namespace='album' AND EXISTS (SELECT 1 ")
            .push(ALBUM_PHOTOS)
            .push("a.id)");
    }
    match (sort, before) {
        // Explicit sorts resume through the pinned cursor row.
        (Some(sort), Some(_)) => album_cursor(&mut builder, sort, album_key, "false"),
        // The default sort continues by album id after an album cursor...
        (None, Some(Cursor::Album(id))) => {
            builder.push(" AND a.id<").push_bind(id);
        }
        // ...and stops once the page has moved past the albums into videos.
        (None, Some(Cursor::Video(_))) => {
            builder.push(" AND false");
        }
        _ => {}
    }
    if !by_date {
        add_filters(&mut builder, &filter, Target::Album);
    }
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1);
    builder
        .push(
            ") UNION ALL (
           SELECT a.id,true AS is_video,a.name,NULL,NULL,NULL,
                  jsonb_build_object('id',a.id,'name',a.name,'kind',a.kind,'version',a.version,
                                     'person_id',a.person_id,'album_id',a.album_id), ",
        )
        .push(video_key)
        .push(" AS sort_key FROM media a WHERE a.available AND a.kind='video'");
    match (sort, before) {
        (Some(sort), Some(_)) => album_cursor(&mut builder, sort, video_key, "true"),
        (None, Some(Cursor::Video(id))) => {
            builder.push(" AND a.id<").push_bind(id);
        }
        _ => {}
    }
    add_filters(&mut builder, &filter, Target::Asset);
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1).push(")");
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "is_video", "id"]);
    } else {
        builder.push(" ORDER BY is_video,id DESC");
    }
    builder
        .push(" LIMIT ")
        .push_bind(limit + 1)
        .push(
            ") SELECT a.id,a.name,a.person_name,a.source_path,a.description,a.video,
                      CASE WHEN a.is_video THEN 1 ELSE (",
        )
        .push("SELECT count(*) ")
        .push(ALBUM_PHOTOS)
        .push("a.id) END AS media_count FROM page a");
    if let Some(sort) = sort {
        sort.order(&mut builder, &["a.sort_key", "a.is_video", "a.id"]);
    } else {
        builder.push(" ORDER BY a.is_video,a.id DESC");
    }
    let mut items: Vec<Album> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| {
            if item.video.is_some() {
                Cursor::Video(item.id)
            } else {
                Cursor::Album(item.id)
            }
        })
    } else {
        None
    };
    Ok(Page { items, next })
}

fn album_cursor(builder: &mut QueryBuilder<'_, Postgres>, sort: Sort, key: &str, is_video: &str) {
    builder
        .push(" AND (")
        .push(key)
        .push(",")
        .push(is_video)
        .push(",a.id) ")
        .push(sort.after())
        .push(" (SELECT sort_key,is_video,id FROM cursor)");
}

pub(super) const ALBUM_PHOTOS: &str = "FROM media_tags r JOIN media m ON m.id=r.media_id
     WHERE m.available AND m.kind='image' AND r.tag_id=";
