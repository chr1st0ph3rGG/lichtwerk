use crate::State;
use sqlx::FromRow;

#[derive(FromRow)]
pub struct Cover {
    pub image: Option<Vec<u8>>,
    pub selected_media_id: Option<i64>,
}

pub const COVER_MAX_BYTES: usize = 1024 * 1024;

pub fn valid_cover_jpeg(bytes: &[u8]) -> bool {
    bytes.len() <= COVER_MAX_BYTES
        && bytes.starts_with(&[0xff, 0xd8, 0xff])
        && bytes.ends_with(&[0xff, 0xd9])
}

pub async fn stored_cover(state: &State, tag: i64) -> sqlx::Result<Option<Cover>> {
    sqlx::query_as!(
        Cover,
        "SELECT image,selected_media_id FROM (
           SELECT image,selected_media_id,0 AS priority FROM tag_covers c
           WHERE tag_id=$1 AND image IS NOT NULL AND
             (selected_media_id IS NULL OR EXISTS (SELECT 1 FROM media WHERE id=c.selected_media_id AND available))
           UNION ALL
           SELECT lua_image,NULL,1 FROM tag_covers WHERE tag_id=$1 AND lua_image IS NOT NULL
         ) covers ORDER BY priority LIMIT 1",
        tag
    )
    .fetch_optional(&state.db)
    .await
}

/// A cover candidate remembered in tag_covers, with its cover priority.
#[derive(FromRow)]
struct SavedCover {
    id: i64,
    version: i64,
    priority: i32,
    scripted: bool,
}

pub async fn automatic_cover(state: &State, tag: i64) -> sqlx::Result<Option<(i64, i64)>> {
    let saved: Option<SavedCover> = sqlx::query_as::<_, SavedCover>(
        "SELECT m.id,m.version,cover_priority(m.name) AS priority,
               COALESCE(m.id=c.lua_media_id,false) AS scripted
         FROM tag_covers c
         JOIN media m ON m.id IN (c.lua_media_id,c.automatic_media_id)
         WHERE c.tag_id=$1 AND m.available AND m.kind='image'
           AND (m.id=c.lua_media_id OR EXISTS (
             SELECT 1 FROM media_tag_assignments r WHERE r.tag_id=c.tag_id AND r.media_id=m.id
           ))
         ORDER BY scripted DESC LIMIT 1",
    )
    .bind(tag)
    .fetch_optional(&state.db)
    .await?;
    let saved_priority = saved.as_ref().map_or(0, |saved| saved.priority);
    if let Some(saved) = saved.as_ref()
        && (saved.scripted || saved.priority == 2)
    {
        return Ok(Some((saved.id, saved.version)));
    }
    let preferred: Option<i64> = sqlx::query_scalar(
        "SELECT m.id FROM media m JOIN media_tag_assignments r ON r.media_id=m.id
         WHERE r.tag_id=$1 AND m.available AND m.kind='image'
           AND cover_priority(m.name)>0 AND cover_priority(m.name)>$2
         ORDER BY cover_priority(m.name) DESC,m.id DESC LIMIT 1",
    )
    .bind(tag)
    .bind(saved_priority)
    .fetch_optional(&state.db)
    .await?;
    let candidate = match (preferred, saved) {
        (Some(id), _) => Some(id),
        (None, Some(saved)) => return Ok(Some((saved.id, saved.version))),
        (None, None) => {
            sqlx::query_scalar(
                "SELECT id FROM (
               SELECT m.id FROM media_tag_assignments r JOIN media m ON m.id=r.media_id
               WHERE r.tag_id=$1 AND m.available AND m.kind='image'
               ORDER BY r.media_id DESC LIMIT 64
             ) recent ORDER BY random() LIMIT 1",
            )
            .bind(tag)
            .fetch_optional(&state.db)
            .await?
        }
    };
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO tag_covers(tag_id,automatic_media_id) VALUES($1,$2)
         ON CONFLICT(tag_id) DO UPDATE SET automatic_media_id=excluded.automatic_media_id
         WHERE NOT EXISTS (
           SELECT 1 FROM media_tag_assignments r JOIN media m ON m.id=r.media_id
           WHERE r.tag_id=$1 AND r.media_id=tag_covers.automatic_media_id AND m.available AND m.kind='image'
             AND cover_priority(m.name) >= (SELECT cover_priority(name) FROM media WHERE id=$2)
         )",
    )
    .bind(tag)
    .bind(candidate)
    .execute(&state.db)
    .await?;
    let cover = sqlx::query!(
        "SELECT m.id,m.version FROM tag_covers c JOIN media m ON m.id=c.automatic_media_id
         WHERE c.tag_id=$1 AND m.available",
        tag
    )
    .fetch_optional(&state.db)
    .await?;
    Ok(cover.map(|cover| (cover.id, cover.version)))
}

pub async fn save_cover(
    state: &State,
    tag: i64,
    image: &[u8],
    source: Option<i64>,
    crop: Option<serde_json::Value>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO tag_covers(tag_id,image,selected_media_id,crop) VALUES($1,$2,$3,$4)
         ON CONFLICT(tag_id) DO UPDATE SET image=excluded.image,
             selected_media_id=excluded.selected_media_id,crop=excluded.crop",
        tag,
        image,
        source,
        crop
    )
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn reset_cover(state: &State, tag: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE tag_covers SET image=NULL,selected_media_id=NULL,crop=NULL WHERE tag_id=$1",
        tag
    )
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn move_item(state: &State, tag: i64, id: i64, direction: i8) -> sqlx::Result<()> {
    let mut tx = state.db.begin().await?;
    let row = sqlx::query!(
        "SELECT namespace,manual_order FROM tags WHERE id=$1 FOR UPDATE",
        tag
    )
    .fetch_one(&mut *tx)
    .await?;
    let photos_only = row.namespace == "album";
    let is_site = row.namespace == "site";
    // Assign ranks only to unranked members. New files append after arranged files.
    let rank_update = if is_site {
        "UPDATE media m SET site_position=p.position FROM ranks p
         WHERE m.site_id=$1 AND m.id=p.media_id"
    } else {
        "UPDATE media_tags r SET position=p.position FROM ranks p
         WHERE r.tag_id=$1 AND r.media_id=p.media_id"
    };
    sqlx::query(&format!(
        "WITH offset_rank AS (SELECT COALESCE(max(position),0) AS last FROM media_tag_assignments WHERE tag_id=$1),
         ranks AS (
           SELECT r.media_id, o.last+row_number() OVER (ORDER BY
                 CASE WHEN $2 THEN m.filename_order END,
                 CASE WHEN $2 THEN m.path END COLLATE \"C\",
                 CASE WHEN NOT $2 THEN m.id END DESC, m.id) AS position
           FROM media_tag_assignments r JOIN media m ON m.id=r.media_id CROSS JOIN offset_rank o
           WHERE r.tag_id=$1 AND r.position IS NULL
         ) {rank_update}"
    ))
    .bind(tag)
    .bind(photos_only)
    .execute(&mut *tx)
    .await?;
    // The rank assignment above ranked every unranked member, so a missing
    // position means the item is not part of this tag and nothing moves.
    let position: Option<i64> = sqlx::query_scalar(
        "SELECT r.position FROM media_tag_assignments r JOIN media m ON m.id=r.media_id
         WHERE r.tag_id=$1 AND r.media_id=$2 AND (NOT $3 OR m.kind='image')",
    )
    .bind(tag)
    .bind(id)
    .bind(photos_only)
    .fetch_one(&mut *tx)
    .await?;
    let Some(position) = position else {
        return tx.rollback().await;
    };
    let (comparison, order) = if direction < 0 {
        ("<", "DESC")
    } else {
        (">", "ASC")
    };
    let neighbour: Option<(i64, Option<i64>)> = sqlx::query_as(&format!(
        "SELECT r.media_id,r.position FROM media_tag_assignments r JOIN media m ON m.id=r.media_id AND m.available
         WHERE r.tag_id=$1 AND r.position{comparison}$2 AND (NOT $3 OR m.kind='image')
         ORDER BY r.position {order} LIMIT 1"
    ))
    .bind(tag)
    .bind(position)
    .bind(photos_only)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((other, other_position)) = neighbour {
        let sql = if is_site {
            "UPDATE media SET site_position=CASE WHEN id=$2 THEN $4::bigint ELSE $5::bigint END
             WHERE site_id=$1 AND id IN ($2,$3)"
        } else {
            "UPDATE media_tags SET position=CASE WHEN media_id=$2 THEN $4::bigint ELSE $5::bigint END
             WHERE tag_id=$1 AND media_id IN ($2,$3)"
        };
        sqlx::query(sql)
            .bind(tag)
            .bind(id)
            .bind(other)
            .bind(other_position)
            .bind(position)
            .execute(&mut *tx)
            .await?;
        if !row.manual_order {
            sqlx::query!("UPDATE tags SET manual_order=true WHERE id=$1", tag)
                .execute(&mut *tx)
                .await?;
        }
    } else {
        return tx.rollback().await;
    }
    tx.commit().await
}

pub async fn reset_order(state: &State, tag: i64) -> sqlx::Result<()> {
    let mut tx = state.db.begin().await?;
    sqlx::query!("UPDATE tags SET manual_order=false WHERE id=$1", tag)
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "UPDATE media_tags SET position=NULL WHERE tag_id=$1 AND position IS NOT NULL",
        tag
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE media SET site_position=NULL WHERE site_id=$1 AND site_position IS NOT NULL",
    )
    .bind(tag)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

async fn require_site(state: &State, site: i64, album: i64) -> sqlx::Result<()> {
    if crate::catalog::album_in_site(state, site, album).await? {
        Ok(())
    } else {
        Err(sqlx::Error::RowNotFound)
    }
}

pub async fn site_stored_cover(
    state: &State,
    site: i64,
    album: i64,
) -> sqlx::Result<Option<Cover>> {
    require_site(state, site, album).await?;
    stored_cover(state, album).await
}

pub async fn site_cover_contains_media(
    state: &State,
    site: i64,
    album: i64,
    media_id: i64,
) -> sqlx::Result<bool> {
    require_site(state, site, album).await?;
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
         WHERE r.tag_id=$1 AND m.id=$2 AND m.available AND m.kind='image')",
    )
    .bind(album)
    .bind(media_id)
    .fetch_one(&state.db)
    .await
}

pub async fn site_automatic_cover(
    state: &State,
    site: i64,
    album: i64,
) -> sqlx::Result<Option<(i64, i64)>> {
    require_site(state, site, album).await?;
    automatic_cover(state, album).await
}

pub async fn save_site_cover(
    state: &State,
    site: i64,
    album: i64,
    image: &[u8],
    source: Option<i64>,
    crop: Option<serde_json::Value>,
) -> sqlx::Result<()> {
    require_site(state, site, album).await?;
    save_cover(state, album, image, source, crop).await
}

pub async fn reset_site_cover(state: &State, site: i64, album: i64) -> sqlx::Result<()> {
    require_site(state, site, album).await?;
    reset_cover(state, album).await
}

pub async fn move_item_site(
    state: &State,
    site: i64,
    album: i64,
    id: i64,
    direction: i8,
) -> sqlx::Result<()> {
    require_site(state, site, album).await?;
    move_item(state, album, id, direction).await
}

pub async fn reset_order_site(state: &State, site: i64, album: i64) -> sqlx::Result<()> {
    require_site(state, site, album).await?;
    reset_order(state, album).await
}
