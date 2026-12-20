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
    sqlx::query_as(
        "SELECT image,selected_media_id FROM (
           SELECT image,selected_media_id,0 AS priority FROM tag_covers c
           WHERE tag_id=$1 AND image IS NOT NULL AND
             (selected_media_id IS NULL OR EXISTS (SELECT 1 FROM media WHERE id=c.selected_media_id AND available))
           UNION ALL
           SELECT lua_image,NULL,1 FROM tag_covers WHERE tag_id=$1 AND lua_image IS NOT NULL
         ) covers ORDER BY priority LIMIT 1",
    ).bind(tag).fetch_optional(&state.db).await
}

pub async fn automatic_cover(state: &State, tag: i64) -> sqlx::Result<Option<(i64, i64)>> {
    let saved: Option<(i64, i64, i32, bool)> = sqlx::query_as(
        "SELECT m.id,m.version,cover_priority(m.name),COALESCE(m.id=c.lua_media_id,false) AS scripted
         FROM tag_covers c
         JOIN media m ON m.id IN (c.lua_media_id,c.automatic_media_id)
         WHERE c.tag_id=$1 AND m.available AND m.kind='image'
           AND (m.id=c.lua_media_id OR EXISTS (
             SELECT 1 FROM media_tags r WHERE r.tag_id=c.tag_id AND r.media_id=m.id
           ))
         ORDER BY scripted DESC LIMIT 1",
    )
    .bind(tag)
    .fetch_optional(&state.db)
    .await?;
    if let Some((id, version, priority, scripted)) = saved
        && (scripted || priority == 2)
    {
        return Ok(Some((id, version)));
    }
    let preferred: Option<i64> = sqlx::query_scalar(
        "SELECT m.id FROM media m JOIN media_tags r ON r.media_id=m.id
         WHERE r.tag_id=$1 AND m.available AND m.kind='image'
           AND cover_priority(m.name)>0 AND cover_priority(m.name)>$2
         ORDER BY cover_priority(m.name) DESC,m.id DESC LIMIT 1",
    )
    .bind(tag)
    .bind(saved.map_or(0, |(_, _, priority, _)| priority))
    .fetch_optional(&state.db)
    .await?;
    let candidate = match (preferred, saved) {
        (Some(id), _) => Some(id),
        (None, Some((id, version, _, _))) => return Ok(Some((id, version))),
        (None, None) => {
            sqlx::query_scalar(
                "SELECT id FROM (
               SELECT m.id FROM media_tags r JOIN media m ON m.id=r.media_id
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
           SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
           WHERE r.tag_id=$1 AND r.media_id=tag_covers.automatic_media_id AND m.available AND m.kind='image'
             AND cover_priority(m.name) >= (SELECT cover_priority(name) FROM media WHERE id=$2)
         )",
    ).bind(tag).bind(candidate).execute(&state.db).await?;
    sqlx::query_as(
        "SELECT m.id,m.version FROM tag_covers c JOIN media m ON m.id=c.automatic_media_id
         WHERE c.tag_id=$1 AND m.available",
    )
    .bind(tag)
    .fetch_optional(&state.db)
    .await
}

pub async fn save_cover(
    state: &State,
    tag: i64,
    image: &[u8],
    source: Option<i64>,
    crop: Option<serde_json::Value>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO tag_covers(tag_id,image,selected_media_id,crop) VALUES($1,$2,$3,$4)
         ON CONFLICT(tag_id) DO UPDATE SET image=excluded.image,
             selected_media_id=excluded.selected_media_id,crop=excluded.crop",
    )
    .bind(tag)
    .bind(image)
    .bind(source)
    .bind(crop)
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn reset_cover(state: &State, tag: i64) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE tag_covers SET image=NULL,selected_media_id=NULL,crop=NULL WHERE tag_id=$1",
    )
    .bind(tag)
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn move_item(state: &State, tag: i64, id: i64, direction: i8) -> sqlx::Result<()> {
    let mut tx = state.db.begin().await?;
    let (namespace, manual): (String, bool) =
        sqlx::query_as("SELECT namespace,manual_order FROM tags WHERE id=$1 FOR UPDATE")
            .bind(tag)
            .fetch_one(&mut *tx)
            .await?;
    // Assign ranks only to unranked members. New files append after arranged files.
    sqlx::query(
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
    ).bind(tag).bind(namespace=="album").execute(&mut *tx).await?;
    let photos_only = namespace == "album";
    let position: i64 = sqlx::query_scalar(
        "SELECT r.position FROM media_tags r JOIN media m ON m.id=r.media_id
         WHERE r.tag_id=$1 AND r.media_id=$2 AND (NOT $3 OR m.kind='image')",
    )
    .bind(tag)
    .bind(id)
    .bind(photos_only)
    .fetch_one(&mut *tx)
    .await?;
    let neighbour = if direction < 0 {
        "SELECT r.media_id,r.position FROM media_tags r JOIN media m ON m.id=r.media_id AND m.available
         WHERE r.tag_id=$1 AND r.position<$2 AND (NOT $3 OR m.kind='image') ORDER BY r.position DESC LIMIT 1"
    } else {
        "SELECT r.media_id,r.position FROM media_tags r JOIN media m ON m.id=r.media_id AND m.available
         WHERE r.tag_id=$1 AND r.position>$2 AND (NOT $3 OR m.kind='image') ORDER BY r.position LIMIT 1"
    };
    if let Some((other, other_position)) = sqlx::query_as::<_, (i64, i64)>(neighbour)
        .bind(tag)
        .bind(position)
        .bind(photos_only)
        .fetch_optional(&mut *tx)
        .await?
    {
        sqlx::query(
            "UPDATE media_tags SET position=CASE WHEN media_id=$2 THEN $4 ELSE $5 END
                     WHERE tag_id=$1 AND media_id IN ($2,$3)",
        )
        .bind(tag)
        .bind(id)
        .bind(other)
        .bind(other_position)
        .bind(position)
        .execute(&mut *tx)
        .await?;
        if !manual {
            sqlx::query("UPDATE tags SET manual_order=true WHERE id=$1")
                .bind(tag)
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
    sqlx::query("UPDATE tags SET manual_order=false WHERE id=$1")
        .bind(tag)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE media_tags SET position=NULL WHERE tag_id=$1 AND position IS NOT NULL")
        .bind(tag)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
