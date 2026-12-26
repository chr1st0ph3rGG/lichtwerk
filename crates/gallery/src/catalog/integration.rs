use super::{
    Album, Cursor, DirectoryEntry, Filter, Label, LabelError, Page, PageError, SiteEntry, Sort,
    Target, albums as catalog_albums, bulk_label, create_person, create_tag, delete_tag,
    directory as catalog_directory, label, media as catalog_media,
    site_albums as catalog_site_albums, sites as catalog_sites,
};
use crate::scan::{integration::Gallery, tick};
use anyhow::Result;
use serde_json::json;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::fs;
use uuid::Uuid;

mod counters;
mod labels;
mod pagination;

async fn stored_counts(db: &PgPool, tag: i64) -> Result<(i64, i64, i64)> {
    Ok(
        sqlx::query_as("SELECT image_count,video_count,album_count FROM tags WHERE id=$1")
            .bind(tag)
            .fetch_one(db)
            .await?,
    )
}

async fn assert_counts(db: &PgPool, tag: i64, expected: (i64, i64, i64)) -> Result<()> {
    assert_eq!(stored_counts(db, tag).await?, expected, "tag {tag}");
    Ok(())
}

async fn person(g: &Gallery, name: &str) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT id FROM tags WHERE namespace='person' AND name=$1 ORDER BY id LIMIT 1",
    )
    .bind(name)
    .fetch_one(&g.state.db)
    .await
    .map_err(Into::into)
}

async fn album_path(g: &Gallery, path: &str) -> Result<i64> {
    sqlx::query_scalar("SELECT id FROM tags WHERE namespace='album' AND source_path=$1")
        .bind(path)
        .fetch_one(&g.state.db)
        .await
        .map_err(Into::into)
}

async fn album_named(g: &Gallery, name: &str) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT id FROM tags WHERE namespace='album' AND name=$1 ORDER BY id LIMIT 1",
    )
    .bind(name)
    .fetch_one(&g.state.db)
    .await
    .map_err(Into::into)
}

async fn scoped_album(g: &Gallery, name: &str, site: i64, photos: &[i64]) -> Result<i64> {
    let album = create_tag(&g.state, "album", name).await?.id;
    let response = g
        .post(&format!("/api/album/{album}/label"), json!({"tag_id":site}))
        .await?;
    assert_eq!(response.status(), 200);
    for &id in photos {
        sqlx::query("DELETE FROM media_tags WHERE media_id=$1 AND tag_namespace='album'")
            .bind(id)
            .execute(&g.state.db)
            .await?;
    }
    bulk_label(&g.state, photos, vec![site, album], None, false).await?;
    Ok(album)
}

async fn pending_count(db: &PgPool) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM pending_tag_counters")
            .fetch_one(db)
            .await?,
    )
}

fn item_ids<T: serde::Serialize>(page: &Page<T>) -> Result<Vec<i64>> {
    page.items
        .iter()
        .map(|item| {
            Ok(serde_json::to_value(item)?["id"]
                .as_i64()
                .expect("serialized item id"))
        })
        .collect()
}

async fn set_modified_ns(g: &Gallery, values: &[(i64, i64)]) -> Result<()> {
    for &(id, modified_ns) in values {
        sqlx::query("UPDATE media SET modified_ns=$2 WHERE id=$1")
            .bind(id)
            .bind(modified_ns)
            .execute(&g.state.db)
            .await?;
    }
    Ok(())
}

async fn apply_migration(pool: &PgPool, sql: &str) -> Result<()> {
    sqlx::raw_sql(sql).execute(pool).await?;
    Ok(())
}

fn assert_scope_conflict(error: LabelError) {
    assert!(matches!(error, LabelError::ScopeConflict), "{error:?}");
}

fn page_error(error: PageError) -> anyhow::Error {
    anyhow::anyhow!("{error:?}")
}

fn cursor_token(cursor: &Cursor) -> String {
    cursor.encode().expect("test cursor encodes")
}

async fn sites(
    state: &crate::State,
    mut filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<SiteEntry>> {
    filter.cursor = cursor.map(|cursor| cursor.encode()).transpose()?;
    catalog_sites(state, filter).await.map_err(page_error)
}

async fn site_albums(
    state: &crate::State,
    site_id: i64,
    mut filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<Album>> {
    filter.cursor = cursor.map(|cursor| cursor.encode()).transpose()?;
    catalog_site_albums(state, site_id, filter)
        .await
        .map_err(page_error)
}

async fn albums(
    state: &crate::State,
    mut filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<Album>> {
    filter.cursor = cursor.map(|cursor| cursor.encode()).transpose()?;
    catalog_albums(state, filter).await.map_err(page_error)
}

async fn directory(
    state: &crate::State,
    mut filter: Filter,
    cursor: Option<Cursor>,
) -> Result<Page<DirectoryEntry>> {
    filter.cursor = cursor.map(|cursor| cursor.encode()).transpose()?;
    catalog_directory(state, filter).await.map_err(page_error)
}

fn assert_invalid<T>(result: Result<Page<T>, PageError>, list: &str) {
    match result {
        Err(PageError::InvalidCursor) => {}
        Err(error) => panic!("{list}: expected invalid cursor rejection, got {error:?}"),
        Ok(_) => panic!("{list}: expected invalid cursor rejection, got a page"),
    }
}
