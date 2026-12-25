use super::{
    ALBUM_MODIFIED_KEY, Asset, Cursor, Filter, Page, PageError, Sort, Target, Term,
    add_common_filters, add_filters, get_tag, push_album_cards,
};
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
    site_id: Option<i64>,
    site_name: Option<String>,
    media_count: i64,
    video: Option<Json<Asset>>,
}

impl Album {
    pub(super) fn id(&self) -> i64 {
        self.id
    }
}

#[derive(Serialize, FromRow)]
pub struct AlbumDetail {
    #[serde(flatten)]
    #[sqlx(flatten)]
    tag: Term,
    media_count: i64,
    site_id: Option<i64>,
    site_name: Option<String>,
}

pub async fn album_detail(state: &State, id: i64) -> sqlx::Result<AlbumDetail> {
    sqlx::query_as(
        "SELECT a.id,a.name,a.namespace,COALESCE(a.description,a.lua_description) AS description,
                a.source_path,a.manual_order,a.image_count AS media_count,
                a.site_id,s.name AS site_name
         FROM tags a LEFT JOIN tags s ON s.id=a.site_id
         WHERE a.id=$1 AND a.namespace='album'",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
}

/// Sort key expressions for the two arms of the album page. Both resolve
/// against the row alias `a`, which is the album tag in the card arm and the
/// media row in the video arm.
pub(super) struct SortKeys {
    pub(super) card: &'static str,
    pub(super) video: &'static str,
}

pub(super) fn album_sort_keys(sort: Option<Sort>) -> SortKeys {
    match sort {
        Some(sort) if sort.by_name() => SortKeys {
            card: "lower(a.name)",
            video: "lower(a.name)",
        },
        Some(_) => SortKeys {
            card: ALBUM_MODIFIED_KEY,
            video: "a.modified_ns",
        },
        None => SortKeys {
            card: "NULL::bigint",
            video: "NULL::bigint",
        },
    }
}

/// Adds the cursor anchor as a CTE with the same sort key columns as the page
/// arms. Both arms compare against it inside the page statement, so a normal
/// page needs one query; an empty page then checks that the anchor still
/// exists to tell the end of the list from a stale cursor.
fn push_anchor_cte(
    builder: &mut QueryBuilder<'_, Postgres>,
    keys: &SortKeys,
    cursor: Cursor,
) -> Result<(), PageError> {
    builder.push(", anchor AS (SELECT ");
    match cursor {
        Cursor::Album(id) => {
            builder
                .push(keys.card)
                .push(
                    " AS sort_key,false AS is_video,a.id,0::bigint AS site_key \
                     FROM tags a WHERE a.id=",
                )
                .push_bind(id)
                .push(" AND a.namespace='album'");
        }
        Cursor::SiteAlbum(site, id) => {
            builder
                .push(keys.card)
                .push(" AS sort_key,false AS is_video,a.id,")
                .push_bind(site)
                .push("::bigint AS site_key FROM tags a WHERE a.id=")
                .push_bind(id)
                .push(" AND a.namespace='album' AND a.site_id=")
                .push_bind(site);
        }
        Cursor::Video(id) => {
            builder
                .push(keys.video)
                .push(
                    " AS sort_key,true AS is_video,a.id,0::bigint AS site_key \
                     FROM media a WHERE a.id=",
                )
                .push_bind(id);
        }
        _ => return Err(PageError::StaleCursor),
    }
    builder.push(")");
    Ok(())
}

/// A name-sorted album anchor is its tag row; a date-sorted one is only valid
/// while the album still has an available photo that provides its sort key.
pub(super) async fn album_anchor_exists(
    state: &State,
    sort: Sort,
    id: i64,
    site: Option<i64>,
) -> Result<bool, PageError> {
    let sql = if sort.by_name() {
        "SELECT EXISTS(SELECT 1 FROM tags a
         WHERE a.id=$1 AND a.namespace='album' AND ($2::bigint IS NULL OR a.site_id=$2))"
    } else {
        "SELECT EXISTS(SELECT 1 FROM tags a JOIN media_tags r ON r.tag_id=a.id
         JOIN media m ON m.id=r.media_id
         WHERE a.id=$1 AND a.namespace='album' AND ($2::bigint IS NULL OR a.site_id=$2)
           AND m.available AND m.kind='image')"
    };
    let exists: bool = sqlx::query_scalar(sql)
        .bind(id)
        .bind(site)
        .fetch_one(&state.db)
        .await?;
    Ok(exists)
}

async fn anchor_exists(state: &State, sort: Sort, cursor: Cursor) -> Result<bool, PageError> {
    match cursor {
        Cursor::Album(id) => album_anchor_exists(state, sort, id, None).await,
        Cursor::SiteAlbum(site, id) => album_anchor_exists(state, sort, id, Some(site)).await,
        Cursor::Video(id) => {
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM media WHERE id=$1)")
                .bind(id)
                .fetch_one(&state.db)
                .await?;
            Ok(exists)
        }
        _ => Ok(false),
    }
}

fn push_card_cursor(
    builder: &mut QueryBuilder<'_, Postgres>,
    keys: &SortKeys,
    sort: Option<Sort>,
    cursor: Option<Cursor>,
) {
    match (sort, cursor) {
        (Some(sort), Some(_)) => {
            builder
                .push(" AND (")
                .push(keys.card)
                .push(",false,c.album_id,COALESCE(c.site_id,0)::bigint) ")
                .push(sort.after())
                .push(" (SELECT sort_key,is_video,id,site_key FROM anchor)");
        }
        (None, Some(Cursor::Album(id))) => {
            builder.push(" AND c.album_id<").push_bind(id);
        }
        (None, Some(Cursor::SiteAlbum(site, id))) => {
            builder
                .push(" AND (c.album_id<")
                .push_bind(id)
                .push(" OR (c.album_id=")
                .push_bind(id)
                .push(" AND COALESCE(c.site_id,0)>")
                .push_bind(site)
                .push("))");
        }
        (None, Some(Cursor::Video(_))) => {
            builder.push(" AND false");
        }
        _ => {}
    }
}

fn push_video_cursor(
    builder: &mut QueryBuilder<'_, Postgres>,
    keys: &SortKeys,
    sort: Option<Sort>,
    cursor: Option<Cursor>,
) {
    match (sort, cursor) {
        (Some(sort), Some(_)) => {
            builder
                .push(" AND (")
                .push(keys.video)
                .push(",true,a.id,0::bigint) ")
                .push(sort.after())
                .push(" (SELECT sort_key,is_video,id,site_key FROM anchor)");
        }
        (None, Some(Cursor::Video(id))) => {
            builder.push(" AND a.id<").push_bind(id);
        }
        _ => {}
    }
}

pub async fn albums(state: &State, filter: Filter) -> Result<Page<Album>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    // Album cards and standalone video cards share one cursor stream: the
    // cursor kind says which row type the id addresses.
    let cursor = match filter.cursor {
        Some(cursor @ (Cursor::Album(_) | Cursor::SiteAlbum(..) | Cursor::Video(_))) => {
            Some(cursor)
        }
        Some(_) => return Err(PageError::StaleCursor),
        None => None,
    };
    let sort = filter.sort;
    let keys = album_sort_keys(sort);
    let mut builder = QueryBuilder::new("WITH ");
    push_album_cards(&mut builder, filter.person, None, true);
    if sort.is_some()
        && let Some(cursor) = cursor
    {
        push_anchor_cte(&mut builder, &keys, cursor)?;
    }
    builder
        .push(
            r#"
            SELECT c.site_id,c.id,c.name,c.person_name,c.source_path,c.description,c.video,
                   c.site_name,CASE WHEN c.is_video THEN 1 ELSE c.image_count END AS media_count
            FROM (SELECT c.site_id,c.album_id AS id,false AS is_video,a.name,
                         p.name AS person_name,a.source_path,
                         COALESCE(a.description,a.lua_description) AS description,NULL::jsonb AS video,"#,
        )
        .push(keys.card)
        .push(
            r#" AS sort_key,COALESCE(c.site_id,0)::bigint AS site_key,s.name AS site_name,
                   a.image_count AS image_count
            FROM cards c
            JOIN tags a ON a.id=c.album_id AND a.namespace='album'
            LEFT JOIN tags p ON p.id=a.source_person_id
            LEFT JOIN tags s ON s.id=c.site_id WHERE true"#,
        );
    add_common_filters(&mut builder, &filter, Target::Album);
    push_card_cursor(&mut builder, &keys, sort, cursor);
    builder
        .push(
            r#"
            UNION ALL SELECT NULL::bigint AS site_id,a.id,true AS is_video,a.name,
                   NULL::text AS person_name,NULL::text AS source_path,NULL::text AS description,
                   jsonb_build_object('id',a.id,'name',a.name,'kind',a.kind,'version',a.version,
                                      'person_id',a.person_id,'album_id',a.album_id) AS video,"#,
        )
        .push(keys.video)
        .push(
            r#" AS sort_key,0::bigint AS site_key,NULL::text AS site_name,1::bigint AS image_count
            FROM media a WHERE a.available AND a.kind='video'"#,
        );
    // The video arm uses the full filter (including a person filter), while
    // the card arm already resolved that person's logical album cards.
    add_filters(&mut builder, &filter, Target::Asset);
    push_video_cursor(&mut builder, &keys, sort, cursor);
    builder.push(") c ");
    if let Some(sort) = sort {
        sort.order(
            &mut builder,
            &["c.sort_key", "c.is_video", "c.id", "c.site_key"],
        );
    } else {
        builder.push(" ORDER BY c.is_video,c.id DESC,c.site_key ASC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1);
    let mut items: Vec<Album> =
        crate::performance::fetch_all(&state.db, builder.build_query_as()).await?;
    if items.is_empty()
        && let (Some(sort), Some(cursor)) = (sort, cursor)
        && !anchor_exists(state, sort, cursor).await?
    {
        return Err(PageError::StaleCursor);
    }
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| {
            if item.video.is_some() {
                Cursor::Video(item.id)
            } else if let Some(site) = item.site_id {
                Cursor::SiteAlbum(site, item.id)
            } else {
                Cursor::Album(item.id)
            }
        })
    } else {
        None
    };
    Ok(Page { items, next })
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
         JOIN media_tag_assignments r ON r.media_id=m.id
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
