use crate::scan::integration::{Gallery, decode};
use crate::scan::tick;
use crate::{auth, catalog, tag_media};
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{fs, net::IpAddr, sync::Arc};
use tower::ServiceExt;

mod access;
mod albums;
mod browsing;
mod covers;
mod files;
mod labels;
mod sites;

async fn collect_media_ids(g: &Gallery, base: &str) -> Result<Vec<i64>> {
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let url = match &cursor {
            Some(cursor) => format!("{base}&cursor={cursor}"),
            None => base.to_owned(),
        };
        let page = g.get(&url).await?;
        for item in page["items"].as_array().expect("media page") {
            ids.push(item["id"].as_i64().expect("media id"));
        }
        cursor = page["next"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(ids)
}

async fn scoped_album(g: &Gallery, name: &str, site: i64, photos: &[i64]) -> Result<i64> {
    let album = catalog::create_tag(&g.state, "album", name).await?.id;
    let response = g
        .post(&format!("/api/album/{album}/label"), json!({"tag_id":site}))
        .await?;
    assert_eq!(response.status(), 200);
    for id in photos {
        sqlx::query("DELETE FROM media_tags WHERE media_id=$1 AND tag_namespace='album'")
            .bind(id)
            .execute(&g.state.db)
            .await?;
    }
    catalog::bulk_label(&g.state, photos, vec![site, album], None, false).await?;
    Ok(album)
}
