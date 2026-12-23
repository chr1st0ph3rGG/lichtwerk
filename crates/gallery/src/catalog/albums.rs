use super::{Asset, Cursor, Filter, Page, PageError, Sort, Target, Term, add_filters, get_tag};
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

impl Album {
    pub(super) fn id(&self) -> i64 {
        self.id
    }
}

/// Person-independent album lookup with the sites the album belongs to.
#[derive(Serialize, FromRow)]
pub struct AlbumDetail {
    #[serde(flatten)]
    #[sqlx(flatten)]
    tag: Term,
    media_count: i64,
    site_ids: Json<Vec<i64>>,
}

impl AlbumDetail {
    pub fn belongs_to_site(&self, site_id: i64) -> bool {
        self.site_ids.0.contains(&site_id)
    }
}

pub async fn album_detail(state: &State, id: i64) -> sqlx::Result<AlbumDetail> {
    sqlx::query_as::<_, AlbumDetail>(
        "SELECT a.id,a.name,a.namespace,COALESCE(a.description,a.lua_description) AS description,
                a.source_path,a.manual_order,
                (SELECT count(*) FROM media_tags r JOIN media m ON m.id=r.media_id
                 WHERE m.available AND m.kind='image' AND r.tag_id=a.id) AS media_count,
                COALESCE((SELECT jsonb_agg(site_id ORDER BY site_id) FROM (
                  SELECT l.tag_id AS site_id
                  FROM tag_links l JOIN tags s ON s.id=l.tag_id AND s.namespace='site'
                  WHERE l.owner_tag_id=a.id
                  UNION
                  SELECT sr.tag_id
                  FROM media_tags ar
                  JOIN media m ON m.id=ar.media_id AND m.available AND m.kind='image'
                  JOIN media_tags sr ON sr.media_id=m.id
                  JOIN tags s ON s.id=sr.tag_id AND s.namespace='site'
                  WHERE ar.tag_id=a.id
                ) sites), '[]'::jsonb) AS site_ids
         FROM tags a WHERE a.id=$1 AND a.namespace='album'",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
}

enum AnchorKey {
    Name(String),
    Date(i64),
}

pub async fn albums(
    state: &State,
    filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<Album>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    // Album cards and standalone video cards share one cursor stream: the
    // cursor kind says which row type the id addresses.
    let cursor = cursor.filter(|cursor| matches!(cursor, Cursor::Album(_) | Cursor::Video(_)));
    let mut builder = QueryBuilder::new("WITH ");
    let sort = filter.sort;
    let by_date = sort.is_some_and(|sort| !sort.by_name());
    let (album_key, video_key) = match sort {
        Some(sort) if sort.by_name() => ("lower(a.name)", "lower(a.name)"),
        Some(_) => ("d.latest", "a.modified_ns"),
        None => ("a.id", "a.id"),
    };
    // Resolve the cursor's sort key before writing the page comparison, so a
    // changed or removed anchor row reports a stale cursor rather than making
    // the tuple comparison NULL and ending the list silently.
    let anchor = match (sort, cursor) {
        (Some(sort), Some(cursor)) => {
            let id = cursor.id();
            let is_video = matches!(cursor, Cursor::Video(_));
            let key = match (sort.by_name(), is_video) {
                (true, false) => {
                    let mut lookup = QueryBuilder::new("SELECT lower(name) FROM tags WHERE id=");
                    lookup.push_bind(id);
                    let key: Option<String> = lookup
                        .build_query_scalar()
                        .fetch_optional(&state.db)
                        .await?;
                    AnchorKey::Name(key.ok_or(PageError::StaleCursor)?)
                }
                (true, true) => {
                    let mut lookup = QueryBuilder::new("SELECT lower(name) FROM media WHERE id=");
                    lookup.push_bind(id);
                    let key: Option<String> = lookup
                        .build_query_scalar()
                        .fetch_optional(&state.db)
                        .await?;
                    AnchorKey::Name(key.ok_or(PageError::StaleCursor)?)
                }
                (false, true) => {
                    let mut lookup = QueryBuilder::new("SELECT modified_ns FROM media WHERE id=");
                    lookup.push_bind(id);
                    let key: Option<i64> = lookup
                        .build_query_scalar()
                        .fetch_optional(&state.db)
                        .await?;
                    AnchorKey::Date(key.ok_or(PageError::StaleCursor)?)
                }
                (false, false) => {
                    let mut lookup = QueryBuilder::new(
                        "SELECT max(m.modified_ns) FROM tags a
                         JOIN media_tags r ON r.tag_id=a.id JOIN media m ON m.id=r.media_id
                         WHERE a.id=",
                    );
                    lookup
                        .push_bind(id)
                        .push(" AND a.namespace='album' AND m.available AND m.kind='image'");
                    add_filters(&mut lookup, &filter, Target::Album);
                    let key: Option<Option<i64>> = lookup
                        .build_query_scalar()
                        .fetch_optional(&state.db)
                        .await?;
                    AnchorKey::Date(key.flatten().ok_or(PageError::StaleCursor)?)
                }
            };
            Some((key, is_video, id))
        }
        _ => None,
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
    match (sort, cursor) {
        // Explicit sorts resume through the resolved cursor anchor.
        (Some(sort), Some(_)) => {
            if let Some((key, is_video, id)) = anchor.as_ref() {
                album_cursor(&mut builder, sort, album_key, "false", key, *is_video, *id);
            }
        }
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
    match (sort, cursor) {
        (Some(sort), Some(_)) => {
            if let Some((key, is_video, id)) = anchor.as_ref() {
                album_cursor(&mut builder, sort, video_key, "true", key, *is_video, *id);
            }
        }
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

fn album_cursor<'a>(
    builder: &mut QueryBuilder<'a, Postgres>,
    sort: Sort,
    key: &str,
    is_video: &str,
    anchor: &'a AnchorKey,
    cursor_is_video: bool,
    cursor_id: i64,
) {
    builder
        .push(" AND (")
        .push(key)
        .push(",")
        .push(is_video)
        .push(",a.id) ")
        .push(sort.after())
        .push(" (");
    match anchor {
        AnchorKey::Name(value) => {
            builder.push_bind(value.as_str());
        }
        AnchorKey::Date(value) => {
            builder.push_bind(*value);
        }
    }
    builder
        .push(",")
        .push_bind(cursor_is_video)
        .push(",")
        .push_bind(cursor_id)
        .push(")");
}

#[derive(Serialize)]
pub struct AlbumTagGroup {
    namespace: String,
    tags: Vec<Term>,
}

/// Tags assigned to the photos of an album, grouped by namespace. Album tags
/// themselves are memberships rather than labels and stay out of the list.
pub async fn album_tags(state: &State, id: i64) -> sqlx::Result<Vec<AlbumTagGroup>> {
    if get_tag(state, id).await?.namespace != "album" {
        return Err(sqlx::Error::RowNotFound);
    }
    let tags: Vec<Term> = sqlx::query_as(
        "SELECT t.id,t.name,t.namespace,COALESCE(t.description,t.lua_description) AS description,
                t.source_path,t.manual_order
         FROM media_tags album
         JOIN media m ON m.id=album.media_id AND m.available AND m.kind='image'
         JOIN media_tags r ON r.media_id=m.id
         JOIN tags t ON t.id=r.tag_id
         WHERE album.tag_id=$1 AND t.namespace<>'album'
         GROUP BY t.id
         ORDER BY t.namespace,t.name,t.id",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let mut groups: Vec<AlbumTagGroup> = Vec::new();
    for tag in tags {
        match groups
            .iter_mut()
            .find(|group| group.namespace == tag.namespace)
        {
            Some(group) => group.tags.push(tag),
            None => groups.push(AlbumTagGroup {
                namespace: tag.namespace.clone(),
                tags: vec![tag],
            }),
        }
    }
    groups.sort_by_key(|group| match group.namespace.as_str() {
        "person" => (0, String::new()),
        "" => (1, String::new()),
        namespace => (2, namespace.to_owned()),
    });
    Ok(groups)
}

pub(super) const ALBUM_PHOTOS: &str = "FROM media_tags r JOIN media m ON m.id=r.media_id
     WHERE m.available AND m.kind='image' AND r.tag_id=";
