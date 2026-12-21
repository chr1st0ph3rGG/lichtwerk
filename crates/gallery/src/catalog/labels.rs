use super::{Term, directory::upsert_tag, tag_parts};
use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, types::Json};
use std::str::FromStr;

#[derive(Deserialize)]
pub struct Label {
    pub person_id: Option<i64>,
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

impl FromStr for Target {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "asset" => Ok(Self::Asset),
            "album" => Ok(Self::Album),
            _ => Err(()),
        }
    }
}

impl Target {
    pub(super) fn relations(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Asset => ("media", "media_id", "media_tags"),
            Self::Album => ("tags", "owner_tag_id", "tag_links"),
        }
    }
}

#[derive(Serialize, FromRow)]
pub struct Labels {
    inferred_person: Option<Json<Term>>,
    people: Json<Vec<Term>>,
    tags: Json<Vec<TagAssignment>>,
}

#[derive(Serialize, Deserialize)]
struct TagAssignment {
    id: i64,
    name: String,
    namespace: String,
    imported: bool,
}

pub async fn labels(state: &State, target: Target, id: i64) -> sqlx::Result<Labels> {
    match target {
        Target::Asset => sqlx::query_as!(
            Labels,
            "SELECT (SELECT (to_jsonb(p) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(p.description,p.lua_description))
                     FROM tags p WHERE p.id=a.person_id) AS \"inferred_person: Json<Term>\",
             COALESCE((SELECT jsonb_agg((to_jsonb(t) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(t.description,t.lua_description)) ORDER BY t.name)
                     FROM media_tags m JOIN tags t ON t.id=m.tag_id
               WHERE m.media_id=a.id AND t.namespace='person' AND NOT m.imported),'[]') AS \"people!: Json<Vec<Term>>\",
             COALESCE((SELECT jsonb_agg(jsonb_build_object('id',t.id,'name',t.name,
               'namespace',t.namespace,'imported',m.imported) ORDER BY t.namespace,t.name)
               FROM media_tags m JOIN tags t ON t.id=m.tag_id
               WHERE m.media_id=a.id AND t.namespace<>'person'),'[]') AS \"tags!: Json<Vec<TagAssignment>>\"
             FROM media a WHERE a.id=$1",
            id
        )
        .fetch_one(&state.db)
        .await,
        Target::Album => sqlx::query_as!(
            Labels,
            "SELECT (SELECT (to_jsonb(p) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(p.description,p.lua_description))
                     FROM tags p WHERE p.id=a.source_person_id) AS \"inferred_person: Json<Term>\",
             COALESCE((SELECT jsonb_agg((to_jsonb(t) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(t.description,t.lua_description)) ORDER BY t.name)
                     FROM tag_links m JOIN tags t ON t.id=m.tag_id
               WHERE m.owner_tag_id=a.id AND t.namespace='person' AND NOT m.imported),'[]') AS \"people!: Json<Vec<Term>>\",
             COALESCE((SELECT jsonb_agg(jsonb_build_object('id',t.id,'name',t.name,
               'namespace',t.namespace,'imported',m.imported) ORDER BY t.namespace,t.name)
               FROM tag_links m JOIN tags t ON t.id=m.tag_id
               WHERE m.owner_tag_id=a.id AND t.namespace<>'person'),'[]') AS \"tags!: Json<Vec<TagAssignment>>\"
             FROM tags a WHERE a.id=$1",
            id
        )
        .fetch_one(&state.db)
        .await,
    }
}

/// Runs the one assignment mutation a label request resolves to. Selecting
/// the exact statement here keeps all four shapes compile-time checked.
async fn apply_label(
    transaction: &mut PgConnection,
    target: Target,
    remove: bool,
    id: i64,
    tag: i64,
) -> sqlx::Result<()> {
    match (target, remove) {
        (Target::Asset, true) => {
            sqlx::query!(
                "DELETE FROM media_tags WHERE media_id=$1 AND tag_id=$2 AND NOT imported",
                id,
                tag
            )
            .execute(transaction)
            .await?;
        }
        (Target::Album, true) => {
            sqlx::query!(
                "DELETE FROM tag_links WHERE owner_tag_id=$1 AND tag_id=$2 AND NOT imported",
                id,
                tag
            )
            .execute(transaction)
            .await?;
        }
        (Target::Asset, false) => {
            sqlx::query!(
                "INSERT INTO media_tags(media_id,tag_id) VALUES ($1,$2)
                 ON CONFLICT(media_id,tag_id) DO UPDATE SET imported=false,lua_managed=false
                 WHERE media_tags.lua_managed",
                id,
                tag
            )
            .execute(transaction)
            .await?;
        }
        (Target::Album, false) => {
            sqlx::query!(
                "INSERT INTO tag_links (owner_tag_id,tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
                id,
                tag
            )
            .execute(transaction)
            .await?;
        }
    }
    Ok(())
}

pub async fn label(state: &State, target: Target, id: i64, label: Label) -> sqlx::Result<Labels> {
    let mut transaction = state.db.begin().await?;
    match target {
        Target::Asset => {
            sqlx::query_scalar!("SELECT id FROM media WHERE id=$1", id)
                .fetch_one(&mut *transaction)
                .await?;
        }
        Target::Album => {
            sqlx::query_scalar!("SELECT id FROM tags WHERE id=$1", id)
                .fetch_one(&mut *transaction)
                .await?;
        }
    }
    if let Some(person) = label.person_id {
        sqlx::query_scalar!(
            "SELECT id FROM tags WHERE id=$1 AND namespace='person'",
            person
        )
        .fetch_one(&mut *transaction)
        .await?;
    }
    let tag = match label.tag.as_deref().and_then(tag_parts) {
        Some((namespace, name)) if !label.remove => {
            Some(upsert_tag(&mut transaction, &namespace, name).await?.id)
        }
        _ => label.tag_id,
    };
    for tag in label.person_id.into_iter().chain(tag) {
        if matches!(target, Target::Album) && tag == id {
            continue;
        }
        apply_label(&mut transaction, target, label.remove, id, tag).await?;
    }
    transaction.commit().await?;
    labels(state, target, id).await
}

pub async fn bulk_label(
    state: &State,
    media_ids: &[i64],
    mut tag_ids: Vec<i64>,
    new_tag: Option<(&str, &str)>,
    remove: bool,
) -> sqlx::Result<u64> {
    let mut transaction = state.db.begin().await?;
    let media_count: i64 = sqlx::query_scalar!(
        "SELECT count(*) AS \"count!\" FROM media WHERE id=ANY($1)",
        media_ids
    )
    .fetch_one(&mut *transaction)
    .await?;
    let tag_count: i64 = sqlx::query_scalar!(
        "SELECT count(*) AS \"count!\" FROM tags WHERE id=ANY($1)",
        &tag_ids
    )
    .fetch_one(&mut *transaction)
    .await?;
    if media_count != media_ids.len() as i64 || tag_count != tag_ids.len() as i64 {
        return Err(sqlx::Error::RowNotFound);
    }

    if let Some((namespace, name)) = new_tag {
        let tag = upsert_tag(&mut transaction, namespace, name).await?;
        if !tag_ids.contains(&tag.id) {
            tag_ids.push(tag.id);
        }
    }
    let result = if remove {
        sqlx::query!(
            "DELETE FROM media_tags WHERE media_id=ANY($1) AND tag_id=ANY($2) AND NOT imported",
            media_ids,
            &tag_ids
        )
        .execute(&mut *transaction)
        .await?
    } else {
        sqlx::query!(
            "INSERT INTO media_tags(media_id,tag_id)
             SELECT m.id,t.id FROM unnest($1::bigint[]) m(id)
             CROSS JOIN unnest($2::bigint[]) t(id)
             ORDER BY m.id,t.id
             ON CONFLICT(media_id,tag_id) DO UPDATE SET imported=false,lua_managed=false
             WHERE media_tags.lua_managed",
            media_ids,
            &tag_ids
        )
        .execute(&mut *transaction)
        .await?
    };
    transaction.commit().await?;
    Ok(result.rows_affected())
}
