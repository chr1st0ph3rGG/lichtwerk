use super::{
    Asset, Cursor, Filter, Page, PageError, Sort, Target, Term, add_common_filters, add_filters,
    get_tag, push_album_cards,
};
use crate::State;
use serde::{Deserialize, Serialize};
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

#[derive(Serialize, Deserialize, FromRow)]
pub struct SiteRef {
    id: i64,
    name: String,
}

/// Person-independent album lookup with the sites the album belongs to.
#[derive(Serialize, FromRow)]
pub struct AlbumDetail {
    #[serde(flatten)]
    #[sqlx(flatten)]
    tag: Term,
    media_count: i64,
    site_ids: Json<Vec<i64>>,
    sites: Json<Vec<SiteRef>>,
}

impl AlbumDetail {
    #[allow(dead_code)]
    pub fn belongs_to_site(&self, site_id: i64) -> bool {
        self.site_ids.0.contains(&site_id)
    }
}

pub async fn album_detail(state: &State, id: i64) -> sqlx::Result<AlbumDetail> {
    sqlx::query_as::<_, AlbumDetail>(
        "WITH album AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,
                  source_path,manual_order
           FROM tags WHERE id=$1 AND namespace='album'
         ), album_sites AS (
           SELECT l.tag_id AS site_id
           FROM tag_links l JOIN tags s ON s.id=l.tag_id AND s.namespace='site'
           WHERE l.owner_tag_id=$1
             AND EXISTS (
               SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
               WHERE r.tag_id=$1 AND m.available AND m.kind='image'
             )
           UNION
           SELECT c.site_id FROM site_album_counts c
           WHERE c.album_id=$1 AND c.media_count>0
         )
         SELECT a.id,a.name,a.namespace,a.description,a.source_path,a.manual_order,
                (SELECT count(*) FROM media_tags r JOIN media m ON m.id=r.media_id
                 WHERE r.tag_id=a.id AND m.available AND m.kind='image') AS media_count,
                COALESCE((SELECT jsonb_agg(site_id ORDER BY site_id) FROM album_sites),'[]'::jsonb) AS site_ids,
                COALESCE((SELECT jsonb_agg(jsonb_build_object('id',s.id,'name',s.name) ORDER BY s.id)
                          FROM album_sites ls JOIN tags s ON s.id=ls.site_id),'[]'::jsonb) AS sites
         FROM album a",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
}

/// Returns whether `(site, album)` is a valid logical album combination.
pub async fn album_in_site(state: &State, site: i64, album: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
           SELECT 1 FROM tags a JOIN tags s ON s.id=$1 AND s.namespace='site'
           WHERE a.id=$2 AND a.namespace='album'
             AND (
               COALESCE((SELECT c.media_count FROM site_album_counts c
                         WHERE c.site_id=s.id AND c.album_id=a.id),0)>0
               OR (
                 EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=a.id AND l.tag_id=s.id)
                 AND EXISTS (
                   SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
                   WHERE r.tag_id=a.id AND m.available AND m.kind='image'
                 )
               )
             )
         )",
    )
    .bind(site)
    .bind(album)
    .fetch_one(&state.db)
    .await
}

/// Returns whether an album tag belongs to at least one logical site album.
/// Standalone album endpoints reject such albums instead of combining sites.
pub async fn album_has_sites(state: &State, album: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
           SELECT 1 FROM site_album_counts c
           WHERE c.album_id=$1 AND c.media_count>0
         ) OR EXISTS (
           SELECT 1 FROM tag_links l JOIN tags s ON s.id=l.tag_id AND s.namespace='site'
           JOIN tags a ON a.id=l.owner_tag_id AND a.namespace='album'
           WHERE l.owner_tag_id=$1
             AND EXISTS (
               SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
               WHERE r.tag_id=a.id AND m.available AND m.kind='image'
             )
         )",
    )
    .bind(album)
    .fetch_one(&state.db)
    .await
}

/// Site-scoped album detail. Its `media_count` covers only the requested
/// logical album, while `site_ids`/`sites` keep the album's associated sites.
pub async fn site_album_detail(state: &State, site: i64, album: i64) -> sqlx::Result<AlbumDetail> {
    sqlx::query_as::<_, AlbumDetail>(
        "WITH album AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,
                  source_path,manual_order
           FROM tags WHERE id=$2 AND namespace='album'
         ), site_value AS (
           SELECT id FROM tags WHERE id=$1 AND namespace='site'
         ), membership AS (
           SELECT
             EXISTS (SELECT 1 FROM tag_links l JOIN site_value s ON s.id=l.tag_id
                     WHERE l.owner_tag_id=$2) AS explicit,
             EXISTS (SELECT 1 FROM media_tags ph JOIN media pm ON pm.id=ph.media_id
                     WHERE ph.tag_id=$2 AND pm.available AND pm.kind='image') AS has_photo,
             COALESCE((SELECT c.media_count FROM site_album_counts c
                       JOIN site_value s ON s.id=c.site_id
                       WHERE c.album_id=$2),0)::bigint AS derived_count
         ), album_sites AS (
           SELECT l.tag_id AS site_id
           FROM tag_links l JOIN tags s ON s.id=l.tag_id AND s.namespace='site'
           WHERE l.owner_tag_id=$2
             AND EXISTS (
               SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
               WHERE r.tag_id=$2 AND m.available AND m.kind='image'
             )
           UNION
           SELECT c.site_id FROM site_album_counts c
           WHERE c.album_id=$2 AND c.media_count>0
         )
         SELECT a.id,a.name,a.namespace,a.description,a.source_path,a.manual_order,
                CASE WHEN m.explicit THEN (
                       SELECT count(*) FROM media_tags r JOIN media m ON m.id=r.media_id
                       WHERE r.tag_id=a.id AND m.available AND m.kind='image'
                     ) ELSE m.derived_count END AS media_count,
                COALESCE((SELECT jsonb_agg(site_id ORDER BY site_id) FROM album_sites),'[]'::jsonb) AS site_ids,
                COALESCE((SELECT jsonb_agg(jsonb_build_object('id',s.id,'name',s.name) ORDER BY s.id)
                          FROM album_sites ls JOIN tags s ON s.id=ls.site_id),'[]'::jsonb) AS sites
         FROM album a CROSS JOIN membership m
         WHERE EXISTS (SELECT 1 FROM site_value)
           AND m.has_photo AND (m.explicit OR m.derived_count>0)",
    )
    .bind(site)
    .bind(album)
    .fetch_one(&state.db)
    .await
}

pub(super) enum AnchorKey {
    Name(String),
    Date(i64),
}

#[derive(Clone, Copy)]
pub(super) struct AnchorRow {
    is_video: bool,
    id: i64,
    site_key: i64,
}

async fn resolve_anchor(
    state: &State,
    sort: Sort,
    cursor: Cursor,
) -> Result<(AnchorKey, AnchorRow), PageError> {
    match (sort.by_name(), cursor) {
        (true, Cursor::Album(id)) => {
            let key: Option<String> = sqlx::query_scalar(
                "SELECT lower(name) FROM tags WHERE id=$1 AND namespace='album'",
            )
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
            Ok((
                AnchorKey::Name(key.ok_or(PageError::StaleCursor)?),
                AnchorRow {
                    is_video: false,
                    id,
                    site_key: 0,
                },
            ))
        }
        (true, Cursor::SiteAlbum(site, id)) => {
            let key: Option<String> = sqlx::query_scalar(
                "SELECT lower(a.name) FROM tags a JOIN tags s ON s.id=$2 AND s.namespace='site'
                 WHERE a.id=$1 AND a.namespace='album'",
            )
            .bind(id)
            .bind(site)
            .fetch_optional(&state.db)
            .await?;
            Ok((
                AnchorKey::Name(key.ok_or(PageError::StaleCursor)?),
                AnchorRow {
                    is_video: false,
                    id,
                    site_key: site,
                },
            ))
        }
        (true, Cursor::Video(id)) => {
            let key: Option<String> =
                sqlx::query_scalar("SELECT lower(name) FROM media WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&state.db)
                    .await?;
            Ok((
                AnchorKey::Name(key.ok_or(PageError::StaleCursor)?),
                AnchorRow {
                    is_video: true,
                    id,
                    site_key: 0,
                },
            ))
        }
        (false, Cursor::Album(id)) => {
            let key: Option<Option<i64>> = sqlx::query_scalar(
                "SELECT max(m.modified_ns) FROM tags a
                 JOIN media_tags r ON r.tag_id=a.id
                 JOIN media m ON m.id=r.media_id
                 WHERE a.id=$1 AND a.namespace='album' AND m.available AND m.kind='image'",
            )
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
            Ok((
                AnchorKey::Date(key.flatten().ok_or(PageError::StaleCursor)?),
                AnchorRow {
                    is_video: false,
                    id,
                    site_key: 0,
                },
            ))
        }
        (false, Cursor::SiteAlbum(site, id)) => {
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
            .bind(site)
            .fetch_optional(&state.db)
            .await?;
            Ok((
                AnchorKey::Date(key.flatten().ok_or(PageError::StaleCursor)?),
                AnchorRow {
                    is_video: false,
                    id,
                    site_key: site,
                },
            ))
        }
        (false, Cursor::Video(id)) => {
            let key: Option<i64> = sqlx::query_scalar("SELECT modified_ns FROM media WHERE id=$1")
                .bind(id)
                .fetch_optional(&state.db)
                .await?;
            Ok((
                AnchorKey::Date(key.ok_or(PageError::StaleCursor)?),
                AnchorRow {
                    is_video: true,
                    id,
                    site_key: 0,
                },
            ))
        }
        _ => Err(PageError::StaleCursor),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_cursor_compare<'a>(
    builder: &mut QueryBuilder<'a, Postgres>,
    sort: Sort,
    key_expr: &str,
    is_video_expr: &str,
    id_expr: &str,
    site_expr: &str,
    anchor: &'a AnchorKey,
    row: AnchorRow,
) {
    builder
        .push(" AND (")
        .push(key_expr)
        .push(",")
        .push(is_video_expr)
        .push(",")
        .push(id_expr)
        .push(",")
        .push(site_expr)
        .push(") ")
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
        .push_bind(row.is_video)
        .push(",")
        .push_bind(row.id)
        .push(",")
        .push_bind(row.site_key)
        .push(")");
}

pub async fn albums(
    state: &State,
    filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<Album>, PageError> {
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    // Album cards and standalone video cards share one cursor stream: the
    // cursor kind says which row type the id addresses.
    let cursor = cursor.filter(|cursor| {
        matches!(
            cursor,
            Cursor::Album(_) | Cursor::SiteAlbum(..) | Cursor::Video(_)
        )
    });
    let sort = filter.sort;
    let by_date = sort.is_some_and(|sort| !sort.by_name());
    let anchor = match (sort, cursor) {
        (Some(sort), Some(cursor)) => Some(resolve_anchor(state, sort, cursor).await?),
        _ => None,
    };
    let sort_key_expr = match sort {
        Some(sort) if sort.by_name() => "lower(a.name)",
        Some(_) => "CASE WHEN c.site_id IS NULL THEN ad.latest ELSE ld.latest END",
        None => "NULL::bigint",
    };
    let video_key_expr = match sort {
        Some(sort) if sort.by_name() => "lower(a.name)",
        Some(_) => "a.modified_ns",
        None => "NULL::bigint",
    };
    let mut builder = QueryBuilder::new("WITH ");
    push_album_cards(&mut builder, filter.person, None, true);
    if by_date {
        builder.push(
            ", logical_dates AS MATERIALIZED (
               SELECT la.site_id, la.album_id, max(m.modified_ns) AS latest
               FROM logical_albums la
               JOIN media_tags r ON r.tag_id=la.album_id
               JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
               WHERE EXISTS (
                 SELECT 1 FROM tag_links l
                 WHERE l.owner_tag_id=la.album_id AND l.tag_id=la.site_id
               ) OR EXISTS (
                 SELECT 1 FROM media_tags st
                 WHERE st.media_id=m.id AND st.tag_id=la.site_id
               )
               GROUP BY la.site_id, la.album_id
             ), album_dates AS MATERIALIZED (
               SELECT r.tag_id AS album_id, max(m.modified_ns) AS latest
               FROM media_tags r JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
               JOIN tags a ON a.id=r.tag_id AND a.namespace='album'
               GROUP BY r.tag_id
             )",
        );
    }
    builder.push(
        ", page AS ((
           SELECT c.site_id,c.album_id AS id,false AS is_video,a.name,
                  p.name AS person_name,a.source_path,
                  COALESCE(a.description,a.lua_description) AS description,
                  NULL::jsonb AS video,",
    );
    builder.push(sort_key_expr).push(
        " AS sort_key,COALESCE(c.site_id,0)::bigint AS site_key,s.name AS site_name
           FROM cards c
           JOIN tags a ON a.id=c.album_id AND a.namespace='album'
           LEFT JOIN tags p ON p.id=a.source_person_id
           LEFT JOIN tags s ON s.id=c.site_id",
    );
    if by_date {
        builder.push(
            " LEFT JOIN logical_dates ld ON ld.site_id=c.site_id AND ld.album_id=c.album_id
              LEFT JOIN album_dates ad ON ad.album_id=c.album_id",
        );
    }
    builder.push(" WHERE true");
    add_common_filters(&mut builder, &filter, Target::Album);
    match (sort, cursor, anchor.as_ref()) {
        (Some(sort), Some(_), Some((key, row))) => push_cursor_compare(
            &mut builder,
            sort,
            sort_key_expr,
            "false",
            "c.album_id",
            "COALESCE(c.site_id,0)::bigint",
            key,
            *row,
        ),
        (None, Some(Cursor::Album(id)), _) => {
            builder.push(" AND c.album_id<").push_bind(id);
        }
        (None, Some(Cursor::SiteAlbum(site, id)), _) => {
            builder
                .push(" AND (c.album_id<")
                .push_bind(id)
                .push(" OR (c.album_id=")
                .push_bind(id)
                .push(" AND COALESCE(c.site_id,0)>")
                .push_bind(site)
                .push("))");
        }
        (None, Some(Cursor::Video(_)), _) => {
            builder.push(" AND false");
        }
        _ => {}
    }
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "id", "site_key"]);
    } else {
        builder.push(" ORDER BY c.album_id DESC,COALESCE(c.site_id,0) ASC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1);
    builder
        .push(") UNION ALL (")
        .push(
            "SELECT NULL::bigint AS site_id,a.id,true AS is_video,a.name,
                    NULL::text AS person_name,NULL::text AS source_path,NULL::text AS description,
                    jsonb_build_object('id',a.id,'name',a.name,'kind',a.kind,'version',a.version,
                                       'person_id',a.person_id,'album_id',a.album_id) AS video,",
        )
        .push(video_key_expr)
        .push(
            " AS sort_key,0::bigint AS site_key,NULL::text AS site_name
             FROM media a WHERE a.available AND a.kind='video'",
        );
    let video_filter = Filter {
        cursor: None,
        sort: filter.sort,
        person: filter.person,
        album: None,
        gallery: None,
        site: None,
        kind: None,
        tags: filter.tags.clone(),
        q: filter.q.clone(),
        scope: None,
        namespace: None,
        initial: None,
        limit: None,
    };
    // The video arm uses the full filter (including a person filter), while
    // the card arm already resolved that person's logical album cards.
    add_filters(&mut builder, &video_filter, Target::Asset);
    match (sort, cursor, anchor.as_ref()) {
        (Some(sort), Some(_), Some((key, row))) => push_cursor_compare(
            &mut builder,
            sort,
            video_key_expr,
            "true",
            "a.id",
            "0::bigint",
            key,
            *row,
        ),
        (None, Some(Cursor::Video(id)), _) => {
            builder.push(" AND a.id<").push_bind(id);
        }
        _ => {}
    }
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder
        .push(" LIMIT ")
        .push_bind(limit + 1)
        .push(")) SELECT c.site_id,c.id,c.name,c.person_name,c.source_path,c.description,c.video,c.site_name,")
        .push("CASE WHEN c.is_video THEN 1 ELSE ")
        .push(super::ALBUM_CARD_COUNT)
        .push(" END AS media_count FROM page c");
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
/// With `site`, only the media of that logical album are considered.
pub async fn album_tags(
    state: &State,
    id: i64,
    site: Option<i64>,
) -> sqlx::Result<Vec<AlbumTagGroup>> {
    if get_tag(state, id).await?.namespace != "album" {
        return Err(sqlx::Error::RowNotFound);
    }
    if let Some(site) = site
        && !album_in_site(state, site, id).await?
    {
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
           AND ($2::bigint IS NULL
                OR EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$1 AND l.tag_id=$2)
                OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$2))
         GROUP BY t.id
         ORDER BY t.namespace,t.name,t.id",
    )
    .bind(id)
    .bind(site)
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
