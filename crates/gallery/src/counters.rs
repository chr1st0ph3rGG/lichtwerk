use sqlx::{Connection, PgConnection, PgPool};

const PENDING_BATCH: i64 = 256;
const FLUSH_THRESHOLD: i64 = 512;

/// Recompute and remove pending affected tags in bounded batches.
pub(crate) async fn flush_pending(connection: &mut PgConnection) -> sqlx::Result<u64> {
    let mut total = 0u64;
    loop {
        let mut transaction = connection.begin().await?;
        let ids: Vec<i64> = sqlx::query_scalar(
            "WITH selected AS (
               SELECT tag_id FROM pending_tag_counters
               ORDER BY tag_id LIMIT $1 FOR UPDATE SKIP LOCKED
             ), deleted AS (
               DELETE FROM pending_tag_counters p USING selected s
               WHERE p.tag_id=s.tag_id RETURNING p.tag_id
             )
             SELECT tag_id FROM deleted ORDER BY tag_id",
        )
        .bind(PENDING_BATCH)
        .fetch_all(&mut *transaction)
        .await?;
        if ids.is_empty() {
            transaction.commit().await?;
            break;
        }
        let count = ids.len() as u64;
        sqlx::query("SELECT refresh_tag_counters($1::bigint[])")
            .bind(&ids)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        total += count;
        if (ids.len() as i64) < PENDING_BATCH {
            break;
        }
    }
    Ok(total)
}

pub(crate) async fn flush_pending_pool(db: &PgPool) -> sqlx::Result<u64> {
    let mut connection = db.acquire().await?;
    flush_pending(&mut connection).await
}

pub(crate) async fn flush_pending_if_needed(connection: &mut PgConnection) -> sqlx::Result<()> {
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM pending_tag_counters")
        .fetch_one(&mut *connection)
        .await?;
    if pending >= FLUSH_THRESHOLD {
        flush_pending(connection).await?;
    }
    Ok(())
}

pub(crate) async fn refresh_all(connection: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query("SELECT refresh_tag_counters(ARRAY(SELECT id FROM tags))")
        .execute(&mut *connection)
        .await?;
    Ok(())
}
