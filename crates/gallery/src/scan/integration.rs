use super::{
    DirectoryClassification, FileEntry, SCAN_LOCK, apply_lua_tags, checked_entry,
    next_directory_entry, plugin::Tag, prepare_rebuild, queue, read_directory, run_scan_if_active,
    tick,
};
use crate::{Settings, State, auth, catalog, http, tag_media};
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::Request,
    response::Response,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tower::ServiceExt;

mod covers;
mod indexer;
mod plugin_config;
mod plugin_fallbacks;
mod plugin_lifecycle;
mod plugin_locations;
mod plugins;
mod rebuild;
mod scanning;

pub(crate) struct Gallery {
    pub(crate) root: PathBuf,
    pub(crate) state: State,
    pub(crate) cookie: String,
}

impl Drop for Gallery {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Gallery {
    pub(crate) async fn new(db: PgPool) -> Result<Self> {
        let gallery = Self::unconfigured(db).await?;
        gallery.first_scan().await?;
        Ok(gallery)
    }

    async fn first_scan(&self) -> Result<()> {
        assert_eq!(self.post("/api/setup", json!({})).await?.status(), 200);
        tick(&self.state).await
    }

    pub(crate) async fn unconfigured(db: PgPool) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("lichtwerk-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root)?;
        let password = uuid::Uuid::new_v4().to_string();
        let state = State {
            db,
            mounts: Default::default(),
            login: Default::default(),
            settings: Arc::new(Settings {
                source: root.join("source"),
                cache: root.join("cache"),
                cache_bytes: 1024 * 1024,
                web: root.join("web"),
                password: Some(auth::hash_password(&password)?),
                secure_cookie: true,
                scan_excludes: crate::scan::default_excludes(),
                ..crate::test_settings()
            }),
        };
        let mut gallery = Self {
            root,
            state,
            cookie: String::new(),
        };
        let source = &gallery.state.settings.source;
        fs::create_dir_all(source.join("Ada/Trip"))?;
        fs::create_dir_all(source.join("Sam/Trip"))?;
        for file in [
            "Ada/Trip/10.jpg",
            "Ada/Trip/2.jpg",
            "Ada/clip.mp4",
            "Sam/Trip/50%_off.jpg",
            "ignored.txt",
            "Ada/notes.txt",
        ] {
            fs::write(source.join(file), b"0123456789")?;
        }
        let login = gallery
            .post("/api/login", json!({"password":password}))
            .await?;
        assert_eq!(login.status(), 200);
        gallery.cookie = login.headers()["set-cookie"]
            .to_str()?
            .split(';')
            .next()
            .unwrap_or_default()
            .into();
        Ok(gallery)
    }

    pub(crate) async fn rescan(&self) -> Result<()> {
        queue(&self.state.db).await?;
        tick(&self.state).await
    }

    pub(crate) async fn request(&self, mut request: Request<Body>) -> Result<Response> {
        if request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_none()
        {
            request.extensions_mut().insert(ConnectInfo(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                40000,
            )));
        }
        Ok(http::router(self.state.clone()).oneshot(request).await?)
    }

    pub(crate) async fn post(&self, path: &str, data: Value) -> Result<Response> {
        self.post_from(IpAddr::V4(Ipv4Addr::LOCALHOST), path, data)
            .await
    }

    pub(crate) async fn post_from(
        &self,
        client: IpAddr,
        path: &str,
        data: Value,
    ) -> Result<Response> {
        let mut request = Request::post(path)
            .header("cookie", &self.cookie)
            .header("x-gallery-request", "1")
            .header("content-type", "application/json")
            .body(Body::from(data.to_string()))?;
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(client, 40000)));
        self.request(request).await
    }

    pub(crate) async fn get(&self, path: &str) -> Result<Value> {
        let response = self
            .request(
                Request::get(path)
                    .header("cookie", &self.cookie)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 200, "{path}");
        decode(response).await
    }

    pub(crate) async fn id(&self, name: &str) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT id FROM media WHERE name=$1")
            .bind(name)
            .fetch_one(&self.state.db)
            .await?)
    }

    pub(crate) async fn album(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT id FROM tags WHERE source_path='Ada/Trip'")
                .fetch_one(&self.state.db)
                .await?,
        )
    }
}

pub(crate) async fn decode(response: Response) -> Result<Value> {
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), 1024 * 1024).await?,
    )?)
}

fn install_tag_script(g: &mut Gallery, source: &str) -> Result<()> {
    let path = g.root.join("tags.lua");
    fs::write(&path, source)?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .tag_script = Some(path);
    Ok(())
}

fn install_plugin_config(g: &mut Gallery, entries: &[&str]) -> Result<()> {
    let path = g.root.join("scan-plugins.json");
    fs::write(&path, serde_json::to_vec(&json!({"plugins":entries}))?)?;
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_plugins_config = Some(path);
    Ok(())
}

fn set_plugins_only(g: &mut Gallery, enabled: bool) -> Result<()> {
    Arc::get_mut(&mut g.state.settings)
        .expect("fixture owns settings")
        .scan_plugins_only = enabled;
    Ok(())
}

async fn tag_id(g: &Gallery, namespace: &str, name: &str) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar(
            "SELECT id FROM tags WHERE namespace=$1 AND name=$2 ORDER BY id LIMIT 1",
        )
        .bind(namespace)
        .bind(name)
        .fetch_optional(&g.state.db)
        .await?,
    )
}

async fn assignment_names(g: &Gallery, file: &str, namespace: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT t.name FROM media_tag_assignments r
         JOIN media m ON m.id=r.media_id JOIN tags t ON t.id=r.tag_id
         WHERE m.name=$1 AND t.namespace=$2 ORDER BY t.name",
    )
    .bind(file)
    .bind(namespace)
    .fetch_all(&g.state.db)
    .await?)
}

async fn album_source_paths(g: &Gallery, name: &str) -> Result<Vec<Option<String>>> {
    Ok(sqlx::query_scalar(
        "SELECT source_path FROM tags WHERE namespace='album' AND name=$1
         ORDER BY source_path NULLS LAST, id",
    )
    .bind(name)
    .fetch_all(&g.state.db)
    .await?)
}
