use super::{Term, directory::upsert_scoped_tag, tag_parts};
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
    /// SQL predicate selecting catalog rows (`a`) that carry the bound tag id.
    pub(super) fn tagged_filter(self) -> &'static str {
        match self {
            Self::Asset => " AND a.id IN (SELECT media_id FROM media_tag_assignments WHERE tag_id=",
            Self::Album => " AND a.id IN (SELECT owner_tag_id FROM tag_assignments WHERE tag_id=",
        }
    }

    /// Locks the affected target rows in a deterministic order before a scope
    /// check.
    fn lock_site_sql(self) -> &'static str {
        match self {
            Self::Asset => "SELECT site_id FROM media WHERE id=ANY($1) ORDER BY id FOR UPDATE",
            Self::Album => "SELECT site_id FROM tags WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        }
    }

    fn set_site_sql(self) -> &'static str {
        match self {
            Self::Asset => {
                "UPDATE media SET site_id=$2,site_imported=false,site_lua_managed=false WHERE id=ANY($1) AND (site_id IS DISTINCT FROM $2 OR site_lua_managed)"
            }
            Self::Album => {
                "UPDATE tags SET site_id=$2 WHERE namespace='album' AND id=ANY($1) AND site_id IS DISTINCT FROM $2"
            }
        }
    }

    fn clear_site_sql(self) -> &'static str {
        match self {
            Self::Asset => {
                "UPDATE media SET site_id=NULL,site_imported=false,site_lua_managed=false,site_position=NULL WHERE id=ANY($1) AND site_id=$2"
            }
            Self::Album => {
                "UPDATE tags SET site_id=NULL WHERE namespace='album' AND id=ANY($1) AND site_id=$2"
            }
        }
    }

    fn add_label_sql(self) -> &'static str {
        match self {
            Self::Asset => {
                "INSERT INTO media_tags(media_id,tag_id,tag_namespace,album_site_key)
                 SELECT $1,id,namespace,CASE WHEN namespace='album' THEN site_key END FROM tags WHERE id=$2
                 ON CONFLICT(media_id,tag_id) DO UPDATE SET imported=false,lua_managed=false
                 WHERE media_tags.lua_managed"
            }
            Self::Album => {
                "INSERT INTO tag_links(owner_tag_id,tag_id,owner_namespace,tag_namespace)
                 SELECT a.id,t.id,a.namespace,t.namespace FROM tags a CROSS JOIN tags t
                 WHERE a.id=$1 AND t.id=$2 ON CONFLICT DO NOTHING"
            }
        }
    }

    fn remove_label_sql(self) -> &'static str {
        match self {
            Self::Asset => "DELETE FROM media_tags WHERE media_id=$1 AND tag_id=$2",
            Self::Album => {
                "DELETE FROM tag_links WHERE owner_tag_id=$1 AND tag_id=$2 AND NOT imported"
            }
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
        Target::Asset => sqlx::query_as::<_, Labels>(
            "SELECT (SELECT (to_jsonb(p) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(p.description,p.lua_description))
                     FROM tags p WHERE p.id=a.person_id) AS inferred_person,
             COALESCE((SELECT jsonb_agg((to_jsonb(t) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(t.description,t.lua_description)) ORDER BY t.name)
                     FROM media_tag_assignments m JOIN tags t ON t.id=m.tag_id
               WHERE m.media_id=a.id AND t.namespace='person' AND (NOT m.imported OR m.lua_managed)),'[]') AS people,
             COALESCE((SELECT jsonb_agg(jsonb_build_object('id',t.id,'name',t.name,
               'namespace',t.namespace,'imported',m.imported) ORDER BY t.namespace,t.name)
               FROM media_tag_assignments m JOIN tags t ON t.id=m.tag_id
               WHERE m.media_id=a.id AND t.namespace<>'person'),'[]') AS tags
             FROM media a WHERE a.id=$1",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await,
        Target::Album => sqlx::query_as::<_, Labels>(
            "SELECT (SELECT (to_jsonb(p) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(p.description,p.lua_description))
                     FROM tags p WHERE p.id=a.source_person_id) AS inferred_person,
             COALESCE((SELECT jsonb_agg((to_jsonb(t) - 'lua_description') ||
                       jsonb_build_object('description', COALESCE(t.description,t.lua_description)) ORDER BY t.name)
                     FROM tag_assignments m JOIN tags t ON t.id=m.tag_id
               WHERE m.owner_tag_id=a.id AND t.namespace='person' AND NOT m.imported),'[]') AS people,
             COALESCE((SELECT jsonb_agg(jsonb_build_object('id',t.id,'name',t.name,
               'namespace',t.namespace,'imported',m.imported) ORDER BY t.namespace,t.name)
               FROM tag_assignments m JOIN tags t ON t.id=m.tag_id
               WHERE m.owner_tag_id=a.id AND t.namespace<>'person'),'[]') AS tags
             FROM tags a WHERE a.id=$1",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await,
    }
}

/// Failure of a label read or write that callers distinguish from a generic
/// database failure.
#[derive(Debug)]
pub enum LabelError {
    /// The label would cross the Site scope shared by media and albums.
    ScopeConflict,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for LabelError {
    fn from(error: sqlx::Error) -> Self {
        if let sqlx::Error::Database(cause) = &error
            && matches!(
                cause.constraint(),
                Some("media_tags_album_scope" | "media_tags_media_scope")
            )
        {
            return Self::ScopeConflict;
        }
        Self::Database(error)
    }
}

impl std::fmt::Display for LabelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ScopeConflict => f.write_str("label assignment crosses Site scope"),
            Self::Database(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LabelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ScopeConflict => None,
            Self::Database(error) => Some(error),
        }
    }
}

async fn apply_site(
    transaction: &mut PgConnection,
    target: Target,
    ids: &[i64],
    site: i64,
    remove: bool,
) -> Result<u64, LabelError> {
    if !remove {
        // Lock the affected rows in a deterministic order before checking their scope.
        let current: Vec<Option<i64>> = sqlx::query_scalar(target.lock_site_sql())
            .bind(ids)
            .fetch_all(&mut *transaction)
            .await?;
        if current.iter().any(|id| id.is_some_and(|id| id != site)) {
            return Err(LabelError::ScopeConflict);
        }
    }
    let sql = if remove {
        target.clear_site_sql()
    } else {
        target.set_site_sql()
    };
    Ok(sqlx::query(sql)
        .bind(ids)
        .bind(site)
        .execute(transaction)
        .await?
        .rows_affected())
}

async fn apply_label(
    transaction: &mut PgConnection,
    target: Target,
    remove: bool,
    id: i64,
    tag: i64,
) -> Result<(), LabelError> {
    let namespace: Option<String> = sqlx::query_scalar("SELECT namespace FROM tags WHERE id=$1")
        .bind(tag)
        .fetch_optional(&mut *transaction)
        .await?;
    let Some(namespace) = namespace else {
        return Err(LabelError::ScopeConflict);
    };
    if namespace == "site" {
        apply_site(transaction, target, &[id], tag, remove).await?;
        return Ok(());
    }
    let sql = if remove {
        target.remove_label_sql()
    } else {
        target.add_label_sql()
    };
    sqlx::query(sql)
        .bind(id)
        .bind(tag)
        .execute(transaction)
        .await?;
    Ok(())
}

async fn common_site(
    transaction: &mut PgConnection,
    media_ids: &[i64],
) -> Result<Option<i64>, LabelError> {
    let sites: Vec<Option<i64>> =
        sqlx::query_scalar("SELECT DISTINCT site_id FROM media WHERE id=ANY($1)")
            .bind(media_ids)
            .fetch_all(transaction)
            .await?;
    if sites.len() > 1 {
        return Err(LabelError::ScopeConflict);
    }
    Ok(sites.first().copied().flatten())
}

pub async fn label(
    state: &State,
    target: Target,
    id: i64,
    label: Label,
) -> Result<Labels, LabelError> {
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
            let site = if namespace == "album" && matches!(target, Target::Asset) {
                common_site(&mut transaction, &[id]).await?
            } else {
                None
            };
            Some(
                upsert_scoped_tag(&mut transaction, &namespace, name, site)
                    .await?
                    .id,
            )
        }
        _ => label.tag_id,
    };
    for tag in label.person_id.into_iter().chain(tag) {
        if matches!(target, Target::Album) && tag == id {
            continue;
        }
        apply_label(&mut transaction, target, label.remove, id, tag).await?;
    }
    if !label.remove && matches!(target, Target::Asset) {
        crate::tag_media::promote_named_covers(&mut transaction, Some(&[id])).await?;
    }
    transaction.commit().await?;
    Ok(labels(state, target, id).await?)
}

pub async fn bulk_label(
    state: &State,
    media_ids: &[i64],
    mut tag_ids: Vec<i64>,
    new_tag: Option<(&str, &str)>,
    remove: bool,
) -> Result<u64, LabelError> {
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
        return Err(sqlx::Error::RowNotFound.into());
    }

    let mut site_ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM tags WHERE id=ANY($1) AND namespace='site' ORDER BY id")
            .bind(&tag_ids)
            .fetch_all(&mut *transaction)
            .await?;
    if let Some(("site", name)) = new_tag {
        let tag = upsert_scoped_tag(&mut transaction, "site", name, None).await?;
        if !site_ids.contains(&tag.id) {
            site_ids.push(tag.id);
        }
    }
    let mut affected = 0;
    if !remove {
        if site_ids.len() > 1 {
            return Err(LabelError::ScopeConflict);
        }
        if let Some(site) = site_ids.first() {
            affected +=
                apply_site(&mut transaction, Target::Asset, media_ids, *site, false).await?;
        }
    }
    if let Some((namespace, name)) = new_tag
        && namespace != "site"
    {
        let site = if namespace == "album" {
            common_site(&mut transaction, media_ids).await?
        } else {
            None
        };
        let tag = upsert_scoped_tag(&mut transaction, namespace, name, site).await?;
        if !tag_ids.contains(&tag.id) {
            tag_ids.push(tag.id);
        }
    }
    let sql = if remove {
        "DELETE FROM media_tags WHERE media_id=ANY($1) AND tag_id=ANY($2)"
    } else {
        "INSERT INTO media_tags(media_id,tag_id,tag_namespace,album_site_key)
         SELECT m.id,t.id,t.namespace,CASE WHEN t.namespace='album' THEN t.site_key END
         FROM unnest($1::bigint[]) m(id)
         CROSS JOIN tags t WHERE t.id=ANY($2) AND t.namespace<>'site'
         ORDER BY m.id,t.id
         ON CONFLICT(media_id,tag_id) DO UPDATE SET imported=false,lua_managed=false
         WHERE media_tags.lua_managed"
    };
    affected += sqlx::query(sql)
        .bind(media_ids)
        .bind(&tag_ids)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    if remove {
        for site in site_ids {
            affected += apply_site(&mut transaction, Target::Asset, media_ids, site, true).await?;
        }
    }
    if !remove {
        crate::tag_media::promote_named_covers(&mut transaction, Some(media_ids)).await?;
    }
    transaction.commit().await?;
    Ok(affected)
}

#[cfg(test)]
mod tests {
    use super::LabelError;
    use sqlx::error::{DatabaseError, ErrorKind};
    use std::borrow::Cow;

    #[derive(Debug)]
    struct ConstraintError(&'static str);

    impl std::fmt::Display for ConstraintError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "constraint {}", self.0)
        }
    }

    impl std::error::Error for ConstraintError {}

    impl DatabaseError for ConstraintError {
        fn message(&self) -> &str {
            "scope mismatch"
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            None
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn constraint(&self) -> Option<&str> {
            Some(self.0)
        }

        fn kind(&self) -> ErrorKind {
            ErrorKind::ForeignKeyViolation
        }
    }

    #[test]
    fn media_tags_scope_constraints_convert_to_scope_conflict() {
        for name in ["media_tags_album_scope", "media_tags_media_scope"] {
            let error = sqlx::Error::Database(Box::new(ConstraintError(name)));
            assert!(
                matches!(LabelError::from(error), LabelError::ScopeConflict),
                "{name}"
            );
        }
        let error = sqlx::Error::Database(Box::new(ConstraintError("media_tags_typed_tag")));
        assert!(matches!(LabelError::from(error), LabelError::Database(_)));
    }
}
