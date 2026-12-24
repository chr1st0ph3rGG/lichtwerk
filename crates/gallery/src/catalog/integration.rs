use super::{bulk_label, create_person, create_tag, delete_tag};
use crate::scan::{integration::Gallery, tick};
use anyhow::Result;
use serde_json::json;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::fs;
use uuid::Uuid;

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

#[sqlx::test]
async fn counters_follow_assignments_bulk_changes_and_album_memberships(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let ada = person(&g, "Ada").await?;
    let sam = person(&g, "Sam").await?;
    let ada_trip = album_path(&g, "Ada/Trip").await?;
    let sam_trip = album_path(&g, "Sam/Trip").await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, sam, (1, 0, 1)).await?;
    assert_counts(&g.state.db, ada_trip, (2, 0, 0)).await?;
    assert_counts(&g.state.db, sam_trip, (1, 0, 0)).await?;

    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;
    let clip = g.id("clip.mp4").await?;

    let theo = create_person(&g.state, "Theo").await?.id;
    assert_counts(&g.state.db, theo, (0, 0, 0)).await?;
    bulk_label(&g.state, &[one, clip], vec![theo], None, false).await?;
    // The image is already in an album, so the person's derived album count includes it.
    assert_counts(&g.state.db, theo, (1, 1, 1)).await?;
    let page = g.get("/api/tags?scope=person&q=Theo").await?;
    assert_eq!(page["items"][0]["image_count"], 1);
    assert_eq!(page["items"][0]["video_count"], 1);
    assert_eq!(page["items"][0]["album_count"], 1);
    bulk_label(&g.state, &[one, clip], vec![theo], None, true).await?;
    assert_counts(&g.state.db, theo, (0, 0, 0)).await?;

    let extra = create_tag(&g.state, "album", "Extra").await?.id;
    bulk_label(&g.state, &[one, two], vec![extra], None, false).await?;
    assert_counts(&g.state.db, extra, (2, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;

    // A direct label in either direction adds no extra album to the person.
    let response = g
        .post(
            &format!("/api/album/{extra}/label"),
            json!({"person_id":ada}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    sqlx::query(
        "INSERT INTO tag_links(owner_tag_id,tag_id,owner_namespace,tag_namespace)
         VALUES($1,$2,'person','album') ON CONFLICT DO NOTHING",
    )
    .bind(ada)
    .bind(extra)
    .execute(&g.state.db)
    .await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;

    // Explicit links to albums without available photos do not count.
    let empty = create_tag(&g.state, "album", "Empty").await?.id;
    let response = g
        .post(
            &format!("/api/album/{empty}/label"),
            json!({"person_id":ada}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    assert_counts(&g.state.db, empty, (0, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;

    bulk_label(&g.state, &[one, two], vec![extra], None, true).await?;
    assert_counts(&g.state.db, extra, (0, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_eq!(
        g.get("/api/tags?scope=person&q=Ada").await?["items"][0]["album_count"],
        1
    );

    // Restoring a photo to the explicitly linked album counts it again once.
    bulk_label(&g.state, &[one], vec![extra], None, false).await?;
    assert_counts(&g.state.db, extra, (1, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;
    bulk_label(&g.state, &[one], vec![extra], None, true).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;

    bulk_label(
        &g.state,
        &[one, two],
        Vec::new(),
        Some(("album", "Bulk Album")),
        false,
    )
    .await?;
    let bulk = album_named(&g, "Bulk Album").await?;
    assert_counts(&g.state.db, bulk, (2, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;
    bulk_label(&g.state, &[one, two], vec![bulk], None, true).await?;
    assert_counts(&g.state.db, bulk, (0, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    Ok(())
}

#[sqlx::test]
async fn availability_changes_and_restoration_update_counters(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let ada = person(&g, "Ada").await?;
    let site = create_tag(&g.state, "site", "Gallery Site").await?.id;
    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;
    let clip = g.id("clip.mp4").await?;
    let album = scoped_album(&g, "Session", site, &[one, two]).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, album, (2, 0, 0)).await?;
    assert_counts(&g.state.db, site, (0, 0, 1)).await?;
    assert_eq!(
        g.get(&format!("/api/sites/{site}")).await?["album_count"],
        1
    );
    assert_eq!(
        g.get(&format!("/api/albums/{album}")).await?["media_count"],
        2
    );

    sqlx::query("UPDATE media SET available=false WHERE id=$1")
        .bind(one)
        .execute(&g.state.db)
        .await?;
    assert_counts(&g.state.db, ada, (1, 1, 1)).await?;
    assert_counts(&g.state.db, album, (1, 0, 0)).await?;
    assert_counts(&g.state.db, site, (0, 0, 1)).await?;

    sqlx::query("UPDATE media SET available=false WHERE id=$1")
        .bind(two)
        .execute(&g.state.db)
        .await?;
    assert_counts(&g.state.db, ada, (0, 1, 0)).await?;
    assert_counts(&g.state.db, album, (0, 0, 0)).await?;
    assert_counts(&g.state.db, site, (0, 0, 0)).await?;
    assert_eq!(
        g.get(&format!("/api/sites/{site}")).await?["album_count"],
        0
    );
    assert_eq!(
        g.get(&format!("/api/albums/{album}")).await?["media_count"],
        0
    );
    let albums = g.get(&format!("/api/albums?person={ada}")).await?;
    assert!(
        albums["items"]
            .as_array()
            .expect("albums")
            .iter()
            .all(|item| item["video"].is_object()),
        "{albums}"
    );

    sqlx::query("UPDATE media SET available=true WHERE id=$1")
        .bind(one)
        .execute(&g.state.db)
        .await?;
    assert_counts(&g.state.db, ada, (1, 1, 1)).await?;
    assert_counts(&g.state.db, album, (1, 0, 0)).await?;
    assert_counts(&g.state.db, site, (0, 0, 1)).await?;
    assert_eq!(
        g.get(&format!("/api/sites/{site}")).await?["album_count"],
        1
    );
    assert_eq!(
        g.get(&format!("/api/albums/{album}")).await?["media_count"],
        1
    );

    sqlx::query("UPDATE media SET available=false WHERE id=$1")
        .bind(clip)
        .execute(&g.state.db)
        .await?;
    assert_counts(&g.state.db, ada, (1, 0, 1)).await?;
    sqlx::query("UPDATE media SET available=true WHERE id=$1")
        .bind(clip)
        .execute(&g.state.db)
        .await?;
    assert_counts(&g.state.db, ada, (1, 1, 1)).await?;
    Ok(())
}

#[sqlx::test]
async fn scan_availability_changes_converge_counters(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let ada = person(&g, "Ada").await?;
    let trip = album_path(&g, "Ada/Trip").await?;
    let source = g.state.settings.source.clone();
    fs::remove_file(source.join("Ada/Trip/2.jpg"))?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_counts(&g.state.db, ada, (1, 1, 1)).await?;
    assert_counts(&g.state.db, trip, (1, 0, 0)).await?;
    assert_eq!(pending_count(&g.state.db).await?, 0);

    fs::write(source.join("Ada/Trip/2.jpg"), b"restored photo")?;
    g.rescan().await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, trip, (2, 0, 0)).await?;
    assert_eq!(pending_count(&g.state.db).await?, 0);
    Ok(())
}

#[sqlx::test]
async fn site_reassignment_repeated_names_and_tag_deletion_update_counters(
    db: PgPool,
) -> Result<()> {
    let g = Gallery::new(db).await?;
    let ada = person(&g, "Ada").await?;
    let a = create_tag(&g.state, "site", "Site A").await?.id;
    let b = create_tag(&g.state, "site", "Site B").await?.id;
    let c = create_tag(&g.state, "site", "Site C").await?.id;
    let one = g.id("2.jpg").await?;
    let two = g.id("10.jpg").await?;

    let first = scoped_album(&g, "Holiday", a, &[one]).await?;
    let second = scoped_album(&g, "Holiday", b, &[two]).await?;
    assert_eq!(stored_counts(&g.state.db, first).await?, (1, 0, 0));
    assert_eq!(stored_counts(&g.state.db, second).await?, (1, 0, 0));
    assert_counts(&g.state.db, a, (0, 0, 1)).await?;
    assert_counts(&g.state.db, b, (0, 0, 1)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;

    bulk_label(&g.state, &[one], vec![first, a], None, true).await?;
    assert_counts(&g.state.db, first, (0, 0, 0)).await?;
    assert_counts(&g.state.db, a, (0, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    let response = g
        .post(
            &format!("/api/album/{first}/label"),
            json!({"tag_id":a,"remove":true}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let response = g
        .post(&format!("/api/album/{first}/label"), json!({"tag_id":c}))
        .await?;
    assert_eq!(response.status(), 200);
    bulk_label(&g.state, &[one], vec![c, first], None, false).await?;
    assert_counts(&g.state.db, first, (1, 0, 0)).await?;
    assert_counts(&g.state.db, second, (1, 0, 0)).await?;
    assert_counts(&g.state.db, c, (0, 0, 1)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;

    let linked = create_person(&g.state, "Linked").await?.id;
    let response = g
        .post(
            &format!("/api/album/{first}/label"),
            json!({"person_id":linked}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    assert_counts(&g.state.db, linked, (0, 0, 1)).await?;

    delete_tag(&g.state, first).await?;
    assert_counts(&g.state.db, c, (0, 0, 0)).await?;
    assert_counts(&g.state.db, second, (1, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, linked, (0, 0, 0)).await?;
    assert_eq!(g.get(&format!("/api/sites/{c}")).await?["album_count"], 0);

    let temp = create_person(&g.state, "Temp").await?.id;
    bulk_label(&g.state, &[one], vec![temp], None, false).await?;
    assert_counts(&g.state.db, temp, (1, 0, 0)).await?;
    delete_tag(&g.state, temp).await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, second, (1, 0, 0)).await?;
    Ok(())
}

#[sqlx::test]
async fn interrupted_scan_pending_updates_drain_and_converge(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let ada = person(&g, "Ada").await?;
    let trip = album_path(&g, "Ada/Trip").await?;
    let one = g.id("2.jpg").await?;

    // Simulate a scan batch that committed catalog changes with deferred counters.
    let mut connection = g.state.db.acquire().await?;
    sqlx::query("SET gallery.defer_counters = 'on'")
        .execute(&mut *connection)
        .await?;
    sqlx::query("UPDATE media SET available=false WHERE id=$1")
        .bind(one)
        .execute(&mut *connection)
        .await?;
    sqlx::query("RESET gallery.defer_counters")
        .execute(&mut *connection)
        .await?;
    drop(connection);
    assert!(pending_count(&g.state.db).await? > 0);
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, trip, (2, 0, 0)).await?;

    tick(&g.state).await?;
    assert_eq!(pending_count(&g.state.db).await?, 0);
    assert_counts(&g.state.db, ada, (1, 1, 1)).await?;
    assert_counts(&g.state.db, trip, (1, 0, 0)).await?;
    Ok(())
}

#[sqlx::test]
async fn pending_counter_updates_drain_in_batches(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let one = g.id("2.jpg").await?;
    let mut connection = g.state.db.acquire().await?;
    sqlx::query("SET gallery.defer_counters = 'on'")
        .execute(&mut *connection)
        .await?;
    sqlx::query(
        "INSERT INTO tags(namespace,name,tag_key)
         SELECT 'album','Batch '||n,'name:batch '||n FROM generate_series(1,300) n",
    )
    .execute(&mut *connection)
    .await?;
    sqlx::query(
        "INSERT INTO media_tags(media_id,tag_id,tag_namespace,album_site_key,imported)
         SELECT $1,id,'album',0,false FROM tags WHERE namespace='album' AND name LIKE 'Batch %'",
    )
    .bind(one)
    .execute(&mut *connection)
    .await?;
    sqlx::query("RESET gallery.defer_counters")
        .execute(&mut *connection)
        .await?;
    drop(connection);
    assert!(pending_count(&g.state.db).await? > 256);

    crate::counters::flush_pending_pool(&g.state.db).await?;
    assert_eq!(pending_count(&g.state.db).await?, 0);
    let updated: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tags
         WHERE namespace='album' AND name LIKE 'Batch %' AND image_count=1",
    )
    .fetch_one(&g.state.db)
    .await?;
    assert_eq!(updated, 300);
    Ok(())
}

#[sqlx::test]
async fn catalog_rebuild_populates_counters_and_reinstalls_triggers(db: PgPool) -> Result<()> {
    let g = Gallery::new(db).await?;
    let response = g
        .post(
            "/api/scan/rebuild",
            json!({"confirmed":true,"confirmation":"REBUILD"}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    tick(&g.state).await?;
    assert_eq!(g.get("/api/status").await?["state"], "done");
    let ada = person(&g, "Ada").await?;
    let trip = album_path(&g, "Ada/Trip").await?;
    assert_counts(&g.state.db, ada, (2, 1, 1)).await?;
    assert_counts(&g.state.db, trip, (2, 0, 0)).await?;

    // Triggers must be attached to the swapped public tables.
    let one = g.id("2.jpg").await?;
    let extra = create_tag(&g.state, "album", "After Rebuild").await?.id;
    bulk_label(&g.state, &[one], vec![extra], None, false).await?;
    assert_counts(&g.state.db, extra, (1, 0, 0)).await?;
    assert_counts(&g.state.db, ada, (2, 1, 2)).await?;
    Ok(())
}

async fn apply_migration(pool: &PgPool, sql: &str) -> Result<()> {
    sqlx::raw_sql(sql).execute(pool).await?;
    Ok(())
}

#[sqlx::test]
async fn migration_backfills_existing_catalog_counters(db: PgPool) -> Result<()> {
    let name = format!("lichtwerk_backfill_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{name}\""))
        .execute(&db)
        .await?;
    let options: PgConnectOptions = (*db.connect_options()).clone().database(&name);
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await?;
    let outcome = async {
        apply_migration(&pool, include_str!("../../migrations/0001_init.sql")).await?;
        sqlx::raw_sql(
            "INSERT INTO tags(id,namespace,name,tag_key) VALUES
               (1,'person','P','name:p'),
               (2,'site','S','name:s'),
               (4,'album','Empty','name:empty');
             INSERT INTO tags(id,namespace,name,tag_key,site_id) VALUES
               (3,'album','A','name:a',2);
             INSERT INTO media(id,path,name,filename_order,kind,person_id,album_id,site_id,size,modified_ns,last_scan,available) VALUES
               (10,'p/a.jpg','a.jpg',decode('00','hex'),'image',1,3,2,1,0,1,true),
               (11,'p/v.mp4','v.mp4',decode('00','hex'),'video',1,NULL,NULL,1,0,1,true),
               (12,'p/missing.jpg','missing.jpg',decode('00','hex'),'image',1,3,2,1,0,1,false);
             INSERT INTO media_tags(media_id,tag_id,tag_namespace,album_site_key,imported) VALUES
               (10,1,'person',NULL,true),
               (11,1,'person',NULL,true),
               (10,3,'album',2,true),
               (12,3,'album',2,true);
             INSERT INTO tag_links(owner_tag_id,tag_id,owner_namespace,tag_namespace)
               VALUES(1,4,'person','album');",
        )
        .execute(&pool)
        .await?;
        apply_migration(
            &pool,
            include_str!("../../migrations/0002_catalog_counters.sql"),
        )
        .await?;
        assert_counts(&pool, 1, (1, 1, 1)).await?;
        assert_counts(&pool, 2, (0, 0, 1)).await?;
        assert_counts(&pool, 3, (1, 0, 0)).await?;
        assert_counts(&pool, 4, (0, 0, 0)).await?;

        sqlx::query("UPDATE media SET available=false WHERE id=10")
            .execute(&pool)
            .await?;
        assert_counts(&pool, 1, (0, 1, 0)).await?;
        assert_counts(&pool, 2, (0, 0, 0)).await?;
        assert_counts(&pool, 3, (0, 0, 0)).await?;
        sqlx::query("UPDATE media SET available=true WHERE id=10")
            .execute(&pool)
            .await?;
        assert_counts(&pool, 1, (1, 1, 1)).await?;
        assert_counts(&pool, 2, (0, 0, 1)).await?;
        assert_counts(&pool, 3, (1, 0, 0)).await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
        .execute(&db)
        .await?;
    outcome
}
