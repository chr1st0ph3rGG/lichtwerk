use crate::State;
use sqlx::{FromRow, PgConnection, QueryBuilder};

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
    // A catalog-backed album cover stays valid only while its photo still
    // belongs to the album; uploaded covers (no selected_media_id) always stay.
    sqlx::query_as::<_, Cover>(
        "SELECT image,selected_media_id FROM (
           SELECT image,selected_media_id,0 AS priority FROM tag_covers c
           WHERE tag_id=$1 AND image IS NOT NULL AND
             (selected_media_id IS NULL OR EXISTS (
               SELECT 1 FROM media m
               WHERE m.id=c.selected_media_id AND m.available AND (
                 (SELECT t.namespace FROM tags t WHERE t.id=c.tag_id) <> 'album'
                 OR EXISTS (
                   SELECT 1 FROM media_tags r
                   WHERE r.media_id=m.id AND r.tag_id=c.tag_id
                     AND r.tag_namespace='album'
                 )
               )
             ))
           UNION ALL
           SELECT lua_image,NULL,1 FROM tag_covers WHERE tag_id=$1 AND lua_image IS NOT NULL
         ) covers ORDER BY priority LIMIT 1",
    )
    .bind(tag)
    .fetch_optional(&state.db)
    .await
}

/// Promote named covers when the catalog changes, rather than searching all
/// assigned media every time a previously selected cover is requested.
pub async fn promote_named_covers(
    connection: &mut PgConnection,
    media_ids: Option<&[i64]>,
) -> sqlx::Result<()> {
    sqlx::query(
        "WITH named AS MATERIALIZED (
           SELECT id,site_id,cover_priority(name) AS priority FROM media
           WHERE available AND kind='image' AND cover_priority(name)>0
             AND ($1::bigint[] IS NULL OR id=ANY($1))
         ), candidates AS (
           SELECT r.tag_id,n.id,n.priority FROM named n JOIN media_tags r ON r.media_id=n.id
           UNION ALL SELECT site_id,id,priority FROM named WHERE site_id IS NOT NULL
         ), preferred AS (
           SELECT DISTINCT ON (tag_id) tag_id,id FROM candidates
           ORDER BY tag_id,priority DESC,id DESC
         )
         INSERT INTO tag_covers(tag_id,automatic_media_id)
         SELECT tag_id,id FROM preferred ORDER BY tag_id
         ON CONFLICT(tag_id) DO UPDATE SET automatic_media_id=excluded.automatic_media_id
         WHERE NOT EXISTS (
           SELECT 1 FROM media m
           WHERE m.id=tag_covers.automatic_media_id AND m.available AND m.kind='image'
             AND (m.site_id=tag_covers.tag_id OR EXISTS (
               SELECT 1 FROM media_tags r WHERE r.tag_id=tag_covers.tag_id AND r.media_id=m.id
             ))
             AND cover_priority(m.name) >= (
               SELECT cover_priority(name) FROM media WHERE id=excluded.automatic_media_id
             )
         )",
    )
    .bind(media_ids)
    .execute(connection)
    .await?;
    Ok(())
}

pub async fn automatic_cover(state: &State, tag: i64) -> sqlx::Result<Option<(i64, i64)>> {
    let saved: Option<(i64, i64)> = sqlx::query_as(
        "SELECT m.id,m.version
         FROM tag_covers c
         JOIN media m ON m.id IN (c.lua_media_id,c.automatic_media_id)
         WHERE c.tag_id=$1 AND m.available AND m.kind='image'
           AND (m.id=c.lua_media_id OR m.site_id=c.tag_id OR EXISTS (
             SELECT 1 FROM media_tags r WHERE r.tag_id=c.tag_id AND r.media_id=m.id
           ))
         ORDER BY COALESCE(m.id=c.lua_media_id,false) DESC LIMIT 1",
    )
    .bind(tag)
    .fetch_optional(&state.db)
    .await?;
    if saved.is_some() {
        return Ok(saved);
    }
    let preferred: Option<i64> = sqlx::query_scalar(
        "SELECT m.id FROM media m
         WHERE m.available AND m.kind='image' AND cover_priority(m.name)>0
           AND (m.site_id=$1 OR EXISTS (
             SELECT 1 FROM media_tags r WHERE r.tag_id=$1 AND r.media_id=m.id
           ))
         ORDER BY cover_priority(m.name) DESC,m.id DESC LIMIT 1",
    )
    .bind(tag)
    .fetch_optional(&state.db)
    .await?;
    let candidate = match preferred {
        Some(id) => Some(id),
        None => {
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
    let mut rank = QueryBuilder::new(
        r#"WITH offset_rank AS (SELECT COALESCE(max(position),0) AS last FROM media_tag_assignments WHERE tag_id="#,
    );
    rank.push_bind(tag)
        .push(
            r#"), ranks AS (
           SELECT r.media_id, o.last+row_number() OVER (ORDER BY
                 CASE WHEN "#,
        )
        .push_bind(photos_only)
        .push(
            r#" THEN m.filename_order END,
                 CASE WHEN "#,
        )
        .push_bind(photos_only)
        .push(
            r#" THEN m.path END COLLATE "C",
                 CASE WHEN NOT "#,
        )
        .push_bind(photos_only)
        .push(
            r#" THEN m.id END DESC, m.id) AS position
           FROM media_tag_assignments r JOIN media m ON m.id=r.media_id CROSS JOIN offset_rank o
           WHERE r.tag_id="#,
        )
        .push_bind(tag)
        .push(" AND r.position IS NULL) ");
    if is_site {
        rank.push("UPDATE media m SET site_position=p.position FROM ranks p WHERE m.site_id=")
            .push_bind(tag)
            .push(" AND m.id=p.media_id");
    } else {
        rank.push("UPDATE media_tags r SET position=p.position FROM ranks p WHERE r.tag_id=")
            .push_bind(tag)
            .push(" AND r.media_id=p.media_id");
    }
    rank.build().execute(&mut *tx).await?;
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
    let mut neighbour = QueryBuilder::new(
        r#"SELECT r.media_id,r.position FROM media_tag_assignments r JOIN media m ON m.id=r.media_id AND m.available
         WHERE r.tag_id="#,
    );
    neighbour
        .push_bind(tag)
        .push(" AND r.position")
        .push(comparison)
        .push_bind(position)
        .push(" AND (NOT ")
        .push_bind(photos_only)
        .push(" OR m.kind='image') ORDER BY r.position ")
        .push(order)
        .push(" LIMIT 1");
    let neighbour: Option<(i64, Option<i64>)> =
        neighbour.build_query_as().fetch_optional(&mut *tx).await?;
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

pub async fn cover_contains_media(state: &State, tag: i64, media_id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_tags r JOIN media m ON m.id=r.media_id
         WHERE r.tag_id=$1 AND r.tag_namespace='album' AND m.id=$2
           AND m.available AND m.kind='image')",
    )
    .bind(tag)
    .bind(media_id)
    .fetch_one(&state.db)
    .await
}

#[cfg(test)]
mod tests {
    use super::{COVER_MAX_BYTES, valid_cover_jpeg};

    fn jpeg_at_limit() -> Vec<u8> {
        let mut bytes = vec![0u8; COVER_MAX_BYTES];
        bytes[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        let end = bytes.len();
        bytes[end - 2..].copy_from_slice(&[0xff, 0xd9]);
        bytes
    }

    #[test]
    fn accepts_jpegs_up_to_the_cover_size_limit() {
        assert!(valid_cover_jpeg(&[
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0xff, 0xd9
        ]));
        assert!(valid_cover_jpeg(&jpeg_at_limit()));
    }

    #[test]
    fn rejects_wrong_markers_empty_and_oversized_payloads() {
        assert!(!valid_cover_jpeg(&[]));
        assert!(!valid_cover_jpeg(&[0xff, 0xd8, 0xff]));
        assert!(!valid_cover_jpeg(&[0xff, 0xd8, 0x00, 0xff, 0xd9]));
        assert!(!valid_cover_jpeg(&[0xff, 0xd8, 0xff, 0x00, 0xd9]));
        let mut oversized = vec![0u8; COVER_MAX_BYTES + 1];
        oversized[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        let end = oversized.len();
        oversized[end - 2..].copy_from_slice(&[0xff, 0xd9]);
        assert!(!valid_cover_jpeg(&oversized));
    }
}
