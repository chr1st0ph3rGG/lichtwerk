use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{FromRow, Postgres, QueryBuilder};

#[derive(Debug, Deserialize, Default)]
pub struct Filter {
    pub before: Option<i64>,
    pub model: Option<i64>,
    pub album: Option<i64>,
    pub kind: Option<String>,
    pub tags: Option<String>,
    pub q: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Serialize, FromRow)]
pub struct Asset {
    id: i64,
    name: String,
    kind: String,
    version: i64,
    model_id: i64,
    album_id: Option<i64>,
}

#[derive(Serialize, FromRow)]
pub struct Album {
    id: i64,
    name: String,
    model_id: i64,
    model_name: String,
    cover_id: Option<i64>,
    cover_version: Option<i64>,
}

#[derive(Serialize, Deserialize, FromRow)]
pub struct Term {
    id: i64,
    name: String,
}

#[derive(Serialize)]
pub struct Page<T> {
    items: Vec<T>,
    next: Option<i64>,
}

#[derive(Serialize)]
pub struct Options {
    models: Vec<Term>,
    albums: Vec<Term>,
    tags: Vec<Term>,
}

#[derive(Deserialize)]
pub struct Label {
    pub model_id: Option<i64>,
    pub tag: Option<String>,
    pub tag_id: Option<i64>,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Clone, Copy)]
pub enum Target {
    Asset,
    Album,
}

impl Target {
    fn relations(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Asset => ("media", "media_id", "media_models", "media_tags"),
            Self::Album => ("albums", "album_id", "album_models", "album_tags"),
        }
    }
}

fn add_filters(builder: &mut QueryBuilder<'_, Postgres>, filter: &Filter, target: Target) {
    let (_, owner, _, tags) = target.relations();
    if let Some(before) = filter.before {
        builder.push(" AND a.id < ").push_bind(before);
    }
    if let Target::Asset = target {
        if let Some(album) = filter.album {
            builder.push(" AND a.album_id=").push_bind(album);
        }
        if let Some(kind) = &filter.kind {
            builder.push(" AND a.kind=").push_bind(kind.clone());
        }
    }
    if let Some(text) = filter.q.as_deref().filter(|text| !text.trim().is_empty()) {
        builder.push(" AND a.name ILIKE ").push_bind(pattern(text));
    }
    if let Some(selected) = &filter.tags {
        let ids = selected
            .split(',')
            .take(12)
            .filter_map(|id| id.parse::<i64>().ok());
        for id in ids {
            builder
                .push(format!(
                    " AND a.id IN (SELECT {owner} FROM {tags} WHERE tag_id="
                ))
                .push_bind(id)
                .push(")");
        }
    }
}

fn model_page(
    builder: &mut QueryBuilder<'_, Postgres>,
    filter: &Filter,
    target: Target,
    model: i64,
    size: i64,
) {
    let (table, owner, models, _) = target.relations();
    let available = match target {
        Target::Asset => "a.available",
        Target::Album => "EXISTS (SELECT 1 FROM media WHERE available AND album_id=a.id)",
    };
    builder
        .push(format!(
            " AND a.id IN ((SELECT a.id FROM {table} a WHERE {available} AND a.model_id="
        ))
        .push_bind(model);
    add_filters(builder, filter, target);
    builder.push(" ORDER BY a.id DESC LIMIT ").push_bind(size)
        .push(format!(") UNION (SELECT a.id FROM {models} r JOIN {table} a ON a.id=r.{owner} WHERE {available} AND r.model_id="))
        .push_bind(model);
    add_filters(builder, filter, target);
    builder
        .push(format!(" ORDER BY r.{owner} DESC LIMIT "))
        .push_bind(size)
        .push("))");
}

fn add_page(builder: &mut QueryBuilder<'_, Postgres>, filter: &Filter, target: Target, size: i64) {
    if let Some(model) = filter.model {
        model_page(builder, filter, target, model, size);
    } else {
        add_filters(builder, filter, target);
    }
    builder.push(" ORDER BY a.id DESC LIMIT ").push_bind(size);
}

fn pattern(text: &str) -> String {
    format!(
        "%{}%",
        text.trim()
            .chars()
            .take(120)
            .collect::<String>()
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

pub async fn media(state: &State, filter: Filter) -> sqlx::Result<Page<Asset>> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let mut builder = QueryBuilder::new(
        "SELECT a.id,a.name,a.kind,a.version,a.model_id,a.album_id FROM media a WHERE a.available",
    );
    add_page(&mut builder, &filter, Target::Asset, i64::from(limit + 1));
    let mut items: Vec<Asset> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| item.id)
    } else {
        None
    };
    Ok(Page { items, next })
}

pub async fn albums(state: &State, filter: Filter) -> sqlx::Result<Page<Album>> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let mut builder = QueryBuilder::new(
        "SELECT a.id,a.name,a.model_id,m.name AS model_name,c.id AS cover_id,c.version AS cover_version
         FROM albums a JOIN models m ON m.id=a.model_id
         JOIN LATERAL (SELECT id,version FROM media WHERE available AND album_id=a.id ORDER BY id DESC LIMIT 1) c ON true
         WHERE true",
    );
    add_page(&mut builder, &filter, Target::Album, i64::from(limit + 1));
    let mut items: Vec<Album> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| item.id)
    } else {
        None
    };
    Ok(Page { items, next })
}

pub async fn options(state: &State, filter: Filter) -> sqlx::Result<Options> {
    let text = pattern(filter.q.as_deref().unwrap_or(""));
    let models =
        sqlx::query_as("SELECT id,name FROM models WHERE name ILIKE $1 ORDER BY name,id LIMIT 100")
            .bind(&text)
            .fetch_all(&state.db);
    let albums = sqlx::query_as(
        "SELECT a.id,a.name FROM albums a WHERE a.name ILIKE $1
         AND EXISTS (SELECT 1 FROM media m WHERE m.available AND m.album_id=a.id)
         ORDER BY a.name,a.id LIMIT 100",
    )
    .bind(&text)
    .fetch_all(&state.db);
    let tags =
        sqlx::query_as("SELECT id,name FROM tags WHERE name ILIKE $1 ORDER BY name,id LIMIT 100")
            .bind(&text)
            .fetch_all(&state.db);
    let (models, albums, tags) = tokio::try_join!(models, albums, tags)?;
    Ok(Options {
        models,
        albums,
        tags,
    })
}

pub async fn create_model(state: &State, name: &str) -> sqlx::Result<Term> {
    sqlx::query_as(
        "INSERT INTO models(name) VALUES($1)
         ON CONFLICT(name) DO UPDATE SET name=excluded.name RETURNING id,name",
    )
    .bind(name)
    .fetch_one(&state.db)
    .await
}

#[derive(Serialize, FromRow)]
pub struct Labels {
    inferred_model: Json<Term>,
    models: Json<Vec<Term>>,
    tags: Json<Vec<Term>>,
}

pub async fn labels(state: &State, target: Target, id: i64) -> sqlx::Result<Labels> {
    let (table, owner, models, tags) = target.relations();
    let sql = format!(
        "SELECT jsonb_build_object('id',m.id,'name',m.name) AS inferred_model,
         COALESCE((SELECT jsonb_agg(jsonb_build_object('id',manual.id,'name',manual.name) ORDER BY manual.name)
           FROM {models} r JOIN models manual ON manual.id=r.model_id WHERE r.{owner}=a.id),'[]') AS models,
         COALESCE((SELECT jsonb_agg(jsonb_build_object('id',tag.id,'name',tag.name) ORDER BY tag.name)
           FROM {tags} r JOIN tags tag ON tag.id=r.tag_id WHERE r.{owner}=a.id),'[]') AS tags
         FROM {table} a JOIN models m ON m.id=a.model_id WHERE a.id=$1",
    );
    sqlx::query_as(&sql).bind(id).fetch_one(&state.db).await
}

pub async fn label(state: &State, target: Target, id: i64, label: Label) -> sqlx::Result<Labels> {
    let (table, owner, models, tags) = target.relations();
    let mut transaction = state.db.begin().await?;
    let exists = format!("SELECT id FROM {table} WHERE id=$1");
    sqlx::query_scalar::<_, i64>(&exists)
        .bind(id)
        .fetch_one(&mut *transaction)
        .await?;
    if let Some(model) = label.model_id {
        let query = if label.remove {
            format!("DELETE FROM {models} WHERE {owner}=$1 AND model_id=$2")
        } else {
            format!("INSERT INTO {models} ({owner},model_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
        };
        sqlx::query(&query)
            .bind(id)
            .bind(model)
            .execute(&mut *transaction)
            .await?;
    }
    let tag_id = match label.tag {
        Some(name) if !label.remove => {
            let name = name.trim();
            Some(
                sqlx::query_scalar(
                    "INSERT INTO tags(name,normalized) VALUES($1,$2)
                 ON CONFLICT(normalized) DO UPDATE SET normalized=excluded.normalized RETURNING id",
                )
                .bind(name)
                .bind(name.to_lowercase())
                .fetch_one(&mut *transaction)
                .await?,
            )
        }
        _ => label.tag_id,
    };
    if let Some(tag) = tag_id {
        let query = if label.remove {
            format!("DELETE FROM {tags} WHERE {owner}=$1 AND tag_id=$2")
        } else {
            format!("INSERT INTO {tags} ({owner},tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
        };
        sqlx::query(&query)
            .bind(id)
            .bind(tag)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    labels(state, target, id).await
}
