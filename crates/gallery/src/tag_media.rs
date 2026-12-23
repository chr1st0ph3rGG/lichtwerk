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
struct SavedCover {
    id: i64,
    version: i64,
    priority: i32,
    scripted: bool,
}

pub async fn automatic_cover(state: &State, tag: i64) -> sqlx::Result<Option<(i64, i64)>> {
    let saved: Option<SavedCover> = sqlx::query_as!(
        SavedCover,
        "SELECT m.id,m.version,cover_priority(m.name) AS \"priority!\",
               COALESCE(m.id=c.lua_media_id,false) AS \"scripted!\"
         FROM tag_covers c
         JOIN media m ON m.id IN (c.lua_media_id,c.automatic_media_id)
         WHERE c.tag_id=$1 AND m.available AND m.kind='image'
           AND (m.id=c.lua_media_id OR EXISTS (
             SELECT 1 FROM media_tags r WHERE r.tag_id=c.tag_id AND r.media_id=m.id
           ))
         ORDER BY \"scripted!\" DESC LIMIT 1",
        tag
    )
    .fetch_optional(&state.db)
    .await?;
    let saved_priority = saved.as_ref().map_or(0, |saved| saved.priority);
    if let Some(saved) = saved.as_ref()
        && (saved.scripted || saved.priority == 2)
    {
        return Ok(Some((saved.id, saved.version)));
    }
    let preferred: Option<i64> = sqlx::query_scalar!(
        "SELECT m.id FROM media m JOIN media_tags r ON r.media_id=m.id
         WHERE r.tag_id=$1 AND m.available AND m.kind='image'
           AND cover_priority(m.name)>0 AND cover_priority(m.name)>$2
         ORDER BY cover_priority(m.name) DESC,m.id DESC LIMIT 1",
        tag,
        saved_priority
    )
    .fetch_optional(&state.db)
    .await?;
    let candidate = match (preferred, saved) {
        (Some(id), _) => Some(id),
        (None, Some(saved)) => return Ok(Some((saved.id, saved.version))),
        (None, None) => {
            sqlx::query_scalar!(
                "SELECT id FROM (
               SELECT m.id FROM media_tags r JOIN media m ON m.id=r.media_id
               WHERE r.tag_id=$1 AND m.available AND m.kind='image'
               ORDER BY r.media_id DESC LIMIT 64
             ) recent ORDER BY random() LIMIT 1",
                tag
            )
            .fetch_optional(&state.db)
            .await?
        }
    };
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    sqlx::query!(
        "INSERT INTO tag_covers(tag_id,automatic_media_id) VALUES($1,$2)
         ON CONFLICT(tag_id) DO UPDATE SET automatic_media_id=excluded.automatic_media_id
         WHERE NOT EXISTS (
           SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
           WHERE r.tag_id=$1 AND r.media_id=tag_covers.automatic_media_id AND m.available AND m.kind='image'
             AND cover_priority(m.name) >= (SELECT cover_priority(name) FROM media WHERE id=$2)
         )",
        tag,
        candidate
    )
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
    // Assign ranks only to unranked members. New files append after arranged files.
    sqlx::query!(
        "WITH offset_rank AS (SELECT COALESCE(max(position),0) AS last FROM media_tags WHERE tag_id=$1),
         ranks AS (
           SELECT r.media_id, o.last+row_number() OVER (ORDER BY
                 CASE WHEN $2 THEN m.filename_order END,
                 CASE WHEN $2 THEN m.path END COLLATE \"C\",
                 CASE WHEN NOT $2 THEN m.id END DESC, m.id) AS position
           FROM media_tags r JOIN media m ON m.id=r.media_id CROSS JOIN offset_rank o
           WHERE r.tag_id=$1 AND r.position IS NULL
         )
         UPDATE media_tags r SET position=p.position FROM ranks p
         WHERE r.tag_id=$1 AND r.media_id=p.media_id",
        tag,
        photos_only
    )
    .execute(&mut *tx)
    .await?;
    // The rank assignment above ranked every unranked member, so a missing
    // position means the item is not part of this tag and nothing moves.
    let Some(position) = sqlx::query_scalar!(
        "SELECT r.position FROM media_tags r JOIN media m ON m.id=r.media_id
         WHERE r.tag_id=$1 AND r.media_id=$2 AND (NOT $3 OR m.kind='image')",
        tag,
        id,
        photos_only
    )
    .fetch_one(&mut *tx)
    .await?
    else {
        return tx.rollback().await;
    };
    let neighbour = if direction < 0 {
        sqlx::query!(
            "SELECT r.media_id,r.position FROM media_tags r JOIN media m ON m.id=r.media_id AND m.available
         WHERE r.tag_id=$1 AND r.position<$2 AND (NOT $3 OR m.kind='image') ORDER BY r.position DESC LIMIT 1",
            tag,
            position,
            photos_only
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| (row.media_id, row.position))
    } else {
        sqlx::query!(
            "SELECT r.media_id,r.position FROM media_tags r JOIN media m ON m.id=r.media_id AND m.available
         WHERE r.tag_id=$1 AND r.position>$2 AND (NOT $3 OR m.kind='image') ORDER BY r.position LIMIT 1",
            tag,
            position,
            photos_only
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| (row.media_id, row.position))
    };
    if let Some((other, other_position)) = neighbour {
        sqlx::query!(
            "UPDATE media_tags SET position=CASE WHEN media_id=$2 THEN $4::bigint ELSE $5::bigint END
                     WHERE tag_id=$1 AND media_id IN ($2,$3)",
            tag,
            id,
            other,
            other_position,
            position
        )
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
    tx.commit().await
}

pub async fn site_stored_cover(
    state: &State,
    site: i64,
    album: i64,
) -> sqlx::Result<Option<Cover>> {
    sqlx::query_as::<_, Cover>(
        "SELECT image,selected_media_id FROM site_album_covers c
         WHERE c.site_id=$1 AND c.album_id=$2 AND c.image IS NOT NULL
           AND (c.selected_media_id IS NULL
                OR EXISTS (SELECT 1 FROM media WHERE id=c.selected_media_id AND available))
         LIMIT 1",
    )
    .bind(site)
    .bind(album)
    .fetch_optional(&state.db)
    .await
}

pub async fn site_cover_contains_media(
    state: &State,
    site: i64,
    album: i64,
    media_id: i64,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
           SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
           WHERE m.id=$3 AND m.available AND m.kind='image' AND r.tag_id=$2
             AND (
               EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
               OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1)
             )
         )",
    )
    .bind(site)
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
    const IN_ALBUM: &str =
        "EXISTS (SELECT 1 FROM media_tags r WHERE r.media_id=m.id AND r.tag_id=$2)
        AND (EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
             OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1))";
    let saved: Option<(i64, i64, i32)> = sqlx::query_as(&format!(
        "SELECT m.id,m.version,cover_priority(m.name)::integer
         FROM site_album_covers c
         JOIN media m ON m.id=c.automatic_media_id AND m.available AND m.kind='image'
         WHERE c.site_id=$1 AND c.album_id=$2 AND {IN_ALBUM}
         LIMIT 1"
    ))
    .bind(site)
    .bind(album)
    .fetch_optional(&state.db)
    .await?;
    let saved_priority = saved.as_ref().map_or(0, |(_, _, priority)| *priority);
    if saved
        .as_ref()
        .is_some_and(|(_, _, priority)| *priority == 2)
    {
        let (id, version, _) = saved.expect("checked saved cover");
        return Ok(Some((id, version)));
    }
    // The global named-cover index can otherwise traverse covers belonging
    // to unrelated albums for every card on a page. Materialize only this
    // album's eligible photos before looking for a higher-priority cover.
    let preferred: Option<(i64, i64)> = sqlx::query_as(
        "WITH album_images AS MATERIALIZED (
           SELECT m.id,m.version,cover_priority(m.name)::integer AS priority
           FROM media_tags r
           JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
           WHERE r.tag_id=$2
             AND (EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
                  OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1))
         )
         SELECT id,version FROM album_images
         WHERE priority>$3 ORDER BY priority DESC,id DESC LIMIT 1",
    )
    .bind(site)
    .bind(album)
    .bind(saved_priority)
    .fetch_optional(&state.db)
    .await?;
    let candidate = match (preferred, saved) {
        (Some(candidate), _) => Some(candidate),
        (None, Some((id, version, _))) => return Ok(Some((id, version))),
        (None, None) => {
            sqlx::query_as(
                "SELECT id,version FROM (
                   SELECT m.id,m.version FROM media_tags r
                   JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
                   WHERE r.tag_id=$2
                     AND (EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
                          OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1))
                   ORDER BY r.media_id DESC LIMIT 64
                 ) recent ORDER BY random() LIMIT 1",
            )
            .bind(site)
            .bind(album)
            .fetch_optional(&state.db)
            .await?
        }
    };
    let Some((candidate_id, _)) = candidate else {
        return Ok(None);
    };
    sqlx::query(&format!(
        "INSERT INTO site_album_covers(site_id,album_id,automatic_media_id) VALUES($1,$2,$3)
         ON CONFLICT(site_id,album_id) DO UPDATE SET automatic_media_id=excluded.automatic_media_id
         WHERE NOT EXISTS (
           SELECT 1 FROM site_album_covers c
           JOIN media m ON m.id=c.automatic_media_id AND m.available AND m.kind='image'
           WHERE c.site_id=$1 AND c.album_id=$2 AND {IN_ALBUM}
             AND cover_priority(m.name) >= (SELECT cover_priority(name) FROM media WHERE id=$3)
         )",
    ))
    .bind(site)
    .bind(album)
    .bind(candidate_id)
    .execute(&state.db)
    .await?;
    let cover: Option<(i64, i64)> = sqlx::query_as(&format!(
        "SELECT m.id,m.version FROM site_album_covers c
         JOIN media m ON m.id=c.automatic_media_id AND m.available AND m.kind='image'
         WHERE c.site_id=$1 AND c.album_id=$2 AND {IN_ALBUM}
         LIMIT 1"
    ))
    .bind(site)
    .bind(album)
    .fetch_optional(&state.db)
    .await?;
    Ok(cover)
}

pub async fn save_site_cover(
    state: &State,
    site: i64,
    album: i64,
    image: &[u8],
    source: Option<i64>,
    crop: Option<serde_json::Value>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO site_album_covers(site_id,album_id,image,selected_media_id,crop)
         VALUES($1,$2,$3,$4,$5)
         ON CONFLICT(site_id,album_id) DO UPDATE SET image=excluded.image,
           selected_media_id=excluded.selected_media_id,crop=excluded.crop",
    )
    .bind(site)
    .bind(album)
    .bind(image)
    .bind(source)
    .bind(crop)
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn reset_site_cover(state: &State, site: i64, album: i64) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE site_album_covers SET image=NULL,selected_media_id=NULL,crop=NULL
         WHERE site_id=$1 AND album_id=$2",
    )
    .bind(site)
    .bind(album)
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn move_item_site(
    state: &State,
    site: i64,
    album: i64,
    id: i64,
    direction: i8,
) -> sqlx::Result<()> {
    let mut tx = state.db.begin().await?;
    let row: Option<String> =
        sqlx::query_scalar("SELECT namespace FROM tags WHERE id=$1 FOR UPDATE")
            .bind(album)
            .fetch_optional(&mut *tx)
            .await?;
    if row.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    sqlx::query(
        "INSERT INTO site_album_orders(site_id,album_id,manual_order) VALUES($1,$2,false)
         ON CONFLICT(site_id,album_id) DO NOTHING",
    )
    .bind(site)
    .bind(album)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "WITH offset_rank AS (
           SELECT COALESCE(max(position),0) AS last FROM site_album_positions
           WHERE site_id=$1 AND album_id=$2
         ), ranks AS (
           SELECT r.media_id, o.last + row_number() OVER (
             ORDER BY m.filename_order,m.path COLLATE \"C\",m.id
           ) AS position
           FROM media_tags r
           JOIN media m ON m.id=r.media_id AND m.available AND m.kind='image'
           CROSS JOIN offset_rank o
           WHERE r.tag_id=$2
             AND NOT EXISTS (
               SELECT 1 FROM site_album_positions p
               WHERE p.site_id=$1 AND p.album_id=$2 AND p.media_id=r.media_id
             )
             AND (
               EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
               OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1)
             )
         )
         INSERT INTO site_album_positions(site_id,album_id,media_id,position)
         SELECT $1,$2,media_id,position FROM ranks
         ON CONFLICT(site_id,album_id,media_id) DO NOTHING",
    )
    .bind(site)
    .bind(album)
    .execute(&mut *tx)
    .await?;
    let position: Option<i64> = sqlx::query_scalar(
        "SELECT p.position FROM site_album_positions p
         JOIN media m ON m.id=p.media_id AND m.available AND m.kind='image'
         WHERE p.site_id=$1 AND p.album_id=$2 AND p.media_id=$3
           AND (
             EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
             OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1)
           )",
    )
    .bind(site)
    .bind(album)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(position) = position else {
        tx.rollback().await?;
        return Ok(());
    };
    let neighbour: Option<(i64, i64)> = if direction < 0 {
        sqlx::query_as(
            "SELECT p.media_id,p.position FROM site_album_positions p
             JOIN media m ON m.id=p.media_id AND m.available AND m.kind='image'
             WHERE p.site_id=$1 AND p.album_id=$2 AND p.position<$3
               AND (
                 EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
                 OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1)
               )
             ORDER BY p.position DESC,p.media_id DESC LIMIT 1",
        )
        .bind(site)
        .bind(album)
        .bind(position)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "SELECT p.media_id,p.position FROM site_album_positions p
             JOIN media m ON m.id=p.media_id AND m.available AND m.kind='image'
             WHERE p.site_id=$1 AND p.album_id=$2 AND p.position>$3
               AND (
                 EXISTS (SELECT 1 FROM tag_links l WHERE l.owner_tag_id=$2 AND l.tag_id=$1)
                 OR EXISTS (SELECT 1 FROM media_tags st WHERE st.media_id=m.id AND st.tag_id=$1)
               )
             ORDER BY p.position,p.media_id LIMIT 1",
        )
        .bind(site)
        .bind(album)
        .bind(position)
        .fetch_optional(&mut *tx)
        .await?
    };
    if let Some((other, other_position)) = neighbour {
        sqlx::query(
            "UPDATE site_album_positions SET position=CASE WHEN media_id=$3 THEN $4 ELSE $5 END
             WHERE site_id=$1 AND album_id=$2 AND media_id IN ($3,$6)",
        )
        .bind(site)
        .bind(album)
        .bind(id)
        .bind(other_position)
        .bind(position)
        .bind(other)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO site_album_orders(site_id,album_id,manual_order) VALUES($1,$2,true)
             ON CONFLICT(site_id,album_id) DO UPDATE SET manual_order=true",
        )
        .bind(site)
        .bind(album)
        .execute(&mut *tx)
        .await?;
    } else {
        tx.rollback().await?;
        return Ok(());
    }
    tx.commit().await
}

pub async fn reset_order_site(state: &State, site: i64, album: i64) -> sqlx::Result<()> {
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM site_album_positions WHERE site_id=$1 AND album_id=$2")
        .bind(site)
        .bind(album)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO site_album_orders(site_id,album_id,manual_order) VALUES($1,$2,false)
         ON CONFLICT(site_id,album_id) DO UPDATE SET manual_order=false",
    )
    .bind(site)
    .bind(album)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}
