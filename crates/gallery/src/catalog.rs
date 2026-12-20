use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, Postgres, QueryBuilder, types::Json};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    NameAsc,
    NameDesc,
    DateAsc,
    DateDesc,
}

impl Sort {
    fn by_name(self) -> bool {
        matches!(self, Self::NameAsc | Self::NameDesc)
    }

    fn direction(self) -> &'static str {
        match self {
            Self::NameAsc | Self::DateAsc => " ASC",
            Self::NameDesc | Self::DateDesc => " DESC",
        }
    }

    fn after(self) -> &'static str {
        match self {
            Self::NameAsc | Self::DateAsc => ">",
            Self::NameDesc | Self::DateDesc => "<",
        }
    }

    fn order(self, builder: &mut QueryBuilder<'_, Postgres>, columns: &[&str]) {
        let mut separated = builder.push(" ORDER BY ").separated(",");
        for column in columns {
            separated.push(*column).push_unseparated(self.direction());
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct Filter {
    pub before: Option<i64>,
    pub sort: Option<Sort>,
    pub person: Option<i64>,
    pub album: Option<i64>,
    pub gallery: Option<i64>,
    pub kind: Option<String>,
    pub tags: Option<String>,
    pub q: Option<String>,
    pub scope: Option<String>,
    pub initial: Option<char>,
    pub limit: Option<u32>,
}

#[derive(Serialize, Deserialize, FromRow)]
pub struct Asset {
    id: i64,
    name: String,
    kind: String,
    version: i64,
    person_id: Option<i64>,
    album_id: Option<i64>,
}

#[derive(Serialize, Deserialize, FromRow)]
pub struct Term {
    pub id: i64,
    pub name: String,
    pub namespace: String,
    pub description: Option<String>,
    pub source_path: Option<String>,
    pub manual_order: bool,
}

#[derive(Serialize, FromRow)]
pub struct Album {
    id: i64,
    name: String,
    person_name: Option<String>,
    source_path: Option<String>,
    description: Option<String>,
    media_count: i64,
    video: Option<Json<Asset>>,
}

#[derive(Serialize, FromRow)]
pub struct DirectoryEntry {
    #[serde(flatten)]
    #[sqlx(flatten)]
    tag: Term,
    media_count: Option<i64>,
    album_count: Option<i64>,
    video_count: Option<i64>,
    image_count: Option<i64>,
}

#[derive(Serialize)]
pub struct Page<T> {
    items: Vec<T>,
    next: Option<i64>,
}

#[derive(Serialize)]
pub struct Options {
    people: Vec<Term>,
    albums: Vec<Term>,
    tags: Vec<Term>,
}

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

impl Target {
    fn relations(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Asset => ("media", "media_id", "media_tags"),
            Self::Album => ("tags", "owner_tag_id", "tag_links"),
        }
    }
}

fn add_filters(builder: &mut QueryBuilder<'_, Postgres>, filter: &Filter, target: Target) {
    let (_, owner, links) = target.relations();
    if let Some(text) = filter.q.as_deref().filter(|text| !text.trim().is_empty()) {
        builder.push(" AND a.name ILIKE ").push_bind(pattern(text));
    }
    let selected = filter
        .tags
        .as_deref()
        .unwrap_or("")
        .split(',')
        .take(12)
        .filter_map(|id| id.parse::<i64>().ok());
    for id in filter.person.into_iter().chain(selected) {
        builder
            .push(format!(
                " AND a.id IN (SELECT {owner} FROM {links} WHERE tag_id="
            ))
            .push_bind(id)
            .push(")");
    }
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
    let anchor = if let Some(id) = filter.gallery.or(filter.album) {
        Some(get_tag(state, id).await?)
    } else {
        None
    };
    let mut builder = QueryBuilder::new(
        "SELECT a.id,a.name,a.kind,a.version,a.person_id,a.album_id FROM media a",
    );
    if let Some(tag) = &anchor {
        builder
            .push(" JOIN media_tags g ON g.media_id=a.id AND g.tag_id=")
            .push_bind(tag.id);
    }
    builder.push(" WHERE a.available");
    if filter.album.is_some() || anchor.as_ref().is_some_and(|tag| tag.namespace == "album") {
        builder.push(" AND a.kind='image'");
    }
    if let Some(kind) = filter.kind.as_deref() {
        builder.push(" AND a.kind=").push_bind(kind);
    }
    if let (Some(album), Some(gallery)) = (filter.album, filter.gallery)
        && album != gallery
    {
        builder
            .push(" AND a.id IN (SELECT media_id FROM media_tags WHERE tag_id=")
            .push_bind(album)
            .push(")");
    }
    add_filters(&mut builder, &filter, Target::Asset);
    if let Some(sort) = filter.sort {
        let key = if sort.by_name() {
            "filename_order"
        } else {
            "modified_ns"
        };
        if let Some(before) = filter.before {
            builder
                .push(" AND (a.")
                .push(key)
                .push(",a.id) ")
                .push(sort.after())
                .push(" (SELECT ")
                .push(key)
                .push(",id FROM media WHERE id=")
                .push_bind(before)
                .push(")");
        }
        let column = format!("a.{key}");
        sort.order(&mut builder, &[&column, "a.id"]);
    } else {
        match anchor {
            Some(tag) if tag.manual_order => {
                if let Some(before) = filter.before {
                    builder.push(" AND (COALESCE(g.position,9223372036854775807),a.filename_order,a.path COLLATE \"C\",a.id) >
                    (SELECT COALESCE(c.position,9223372036854775807),b.filename_order,b.path COLLATE \"C\",b.id
                     FROM media b JOIN media_tags c ON c.media_id=b.id WHERE c.tag_id=")
                    .push_bind(tag.id).push(" AND b.id=").push_bind(before).push(")");
                }
                builder.push(
                    " ORDER BY g.position NULLS LAST,a.filename_order,a.path COLLATE \"C\",a.id",
                );
            }
            Some(tag) if tag.namespace == "album" => {
                if let Some(before) = filter.before {
                    builder
                        .push(
                            " AND (a.filename_order,a.path COLLATE \"C\",a.id) >
                    (SELECT filename_order,path COLLATE \"C\",id FROM media WHERE id=",
                        )
                        .push_bind(before)
                        .push(")");
                }
                builder.push(" ORDER BY a.filename_order,a.path COLLATE \"C\",a.id");
            }
            _ => {
                if let Some(before) = filter.before {
                    builder.push(" AND a.id<").push_bind(before);
                }
                builder.push(" ORDER BY a.id DESC");
            }
        }
    }
    builder.push(" LIMIT ").push_bind(i64::from(limit + 1));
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
    let limit = i64::from(filter.limit.unwrap_or(72).clamp(1, 100));
    // Positive cursors are tag IDs. Negative cursors identify standalone video cards.
    let mut builder = QueryBuilder::new("WITH ");
    let sort = filter.sort;
    let by_date = sort.is_some_and(|sort| !sort.by_name());
    let (album_key, video_key) = match sort {
        Some(sort) if sort.by_name() => ("lower(a.name)", "lower(a.name)"),
        Some(_) => ("d.latest", "a.modified_ns"),
        None => ("a.id", "a.id"),
    };
    if by_date {
        builder.push(
            "folder_dates AS MATERIALIZED (
               SELECT a.id, max(m.modified_ns) AS latest FROM tags a
               JOIN media_tags r ON r.tag_id=a.id JOIN media m ON m.id=r.media_id
               WHERE a.namespace='album' AND m.available AND m.kind='image'",
        );
        add_filters(&mut builder, &filter, Target::Album);
        builder.push(" GROUP BY a.id), ");
    }
    if let (Some(_), Some(before)) = (sort, filter.before) {
        let (table, key, is_video) = if before < 0 {
            ("media", video_key, "true")
        } else {
            ("tags", album_key, "false")
        };
        builder
            .push("cursor AS (SELECT ")
            .push(key)
            .push(" AS sort_key,")
            .push(is_video)
            .push(" AS is_video,a.id FROM ")
            .push(table)
            .push(" a");
        if by_date && before >= 0 {
            builder.push(" JOIN folder_dates d ON d.id=a.id");
        }
        builder
            .push(" WHERE a.id=")
            .push_bind(before.saturating_abs())
            .push("), ");
    }
    builder
        .push(
            "page AS ((SELECT a.id,false AS is_video,a.name,p.name AS person_name,a.source_path,
                   COALESCE(a.description,a.lua_description) AS description,
                   NULL::jsonb AS video, ",
        )
        .push(album_key)
        .push(" AS sort_key FROM tags a LEFT JOIN tags p ON p.id=a.source_person_id");
    if by_date {
        builder.push(" JOIN folder_dates d ON d.id=a.id WHERE true");
    } else {
        builder
            .push(" WHERE a.namespace='album' AND EXISTS (SELECT 1 ")
            .push(ALBUM_PHOTOS)
            .push("a.id)");
    }
    if let Some(sort) = sort {
        if filter.before.is_some() {
            album_cursor(&mut builder, sort, album_key, "false");
        }
    } else {
        match filter.before {
            Some(id) if id < 0 => {
                builder.push(" AND false");
            }
            Some(id) => {
                builder.push(" AND a.id<").push_bind(id);
            }
            None => {}
        }
    }
    if !by_date {
        add_filters(&mut builder, &filter, Target::Album);
    }
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1);
    builder
        .push(
            ") UNION ALL (
           SELECT a.id,true AS is_video,a.name,NULL,NULL,NULL,
                  jsonb_build_object('id',a.id,'name',a.name,'kind',a.kind,'version',a.version,
                                     'person_id',a.person_id,'album_id',a.album_id), ",
        )
        .push(video_key)
        .push(" AS sort_key FROM media a WHERE a.available AND a.kind='video'");
    if let Some(sort) = sort {
        if filter.before.is_some() {
            album_cursor(&mut builder, sort, video_key, "true");
        }
    } else if let Some(id) = filter.before.filter(|id| *id < 0) {
        builder.push(" AND a.id<").push_bind(id.saturating_neg());
    }
    add_filters(&mut builder, &filter, Target::Asset);
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "id"]);
    } else {
        builder.push(" ORDER BY a.id DESC");
    }
    builder.push(" LIMIT ").push_bind(limit + 1).push(")");
    if let Some(sort) = sort {
        sort.order(&mut builder, &["sort_key", "is_video", "id"]);
    } else {
        builder.push(" ORDER BY is_video,id DESC");
    }
    builder
        .push(" LIMIT ")
        .push_bind(limit + 1)
        .push(
            ") SELECT CASE WHEN a.is_video THEN -a.id ELSE a.id END AS id,
                      a.name,a.person_name,a.source_path,a.description,a.video,
                      CASE WHEN a.is_video THEN 1 ELSE (",
        )
        .push("SELECT count(*) ")
        .push(ALBUM_PHOTOS)
        .push("a.id) END AS media_count FROM page a");
    if let Some(sort) = sort {
        sort.order(&mut builder, &["a.sort_key", "a.is_video", "a.id"]);
    } else {
        builder.push(" ORDER BY a.is_video,a.id DESC");
    }
    let mut items: Vec<Album> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| item.id)
    } else {
        None
    };
    Ok(Page { items, next })
}

fn album_cursor(builder: &mut QueryBuilder<'_, Postgres>, sort: Sort, key: &str, is_video: &str) {
    builder
        .push(" AND (")
        .push(key)
        .push(",")
        .push(is_video)
        .push(",a.id) ")
        .push(sort.after())
        .push(" (SELECT sort_key,is_video,id FROM cursor)");
}

const ALBUM_PHOTOS: &str = "FROM media_tags r JOIN media m ON m.id=r.media_id
     WHERE m.available AND m.kind='image' AND r.tag_id=";

pub async fn directory(state: &State, filter: Filter) -> sqlx::Result<Page<DirectoryEntry>> {
    let limit = filter.limit.unwrap_or(72).clamp(1, 100);
    let mut builder = QueryBuilder::new(
        "WITH page AS (
           SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags WHERE true",
    );
    match filter.scope.as_deref() {
        Some("person") => builder.push(" AND namespace='person'"),
        Some("album") => builder.push(" AND namespace='album'"),
        Some("general") => builder.push(" AND namespace NOT IN ('person','album')"),
        _ => &mut builder,
    };
    if filter.scope.as_deref() == Some("person") {
        match filter.initial {
            Some('#') => {
                builder.push(" AND name COLLATE \"C\" !~ '^[A-Za-z]'");
            }
            Some(letter) if letter.is_ascii_alphabetic() => {
                builder
                    .push(" AND name COLLATE \"C\" ILIKE ")
                    .push_bind(format!("{letter}%"));
            }
            _ => {}
        }
    }
    if let Some(query) = filter.q.as_deref().filter(|query| !query.trim().is_empty()) {
        let needle = pattern(query);
        builder
            .push(" AND (name ILIKE ")
            .push_bind(needle.clone())
            .push(" OR namespace||'::'||name ILIKE ")
            .push_bind(needle)
            .push(")");
    }
    let sort = filter.sort.unwrap_or(Sort::NameAsc);
    let name_order = match filter.sort {
        None => "name",
        Some(_) => "lower(name)",
    };
    if let Some(before) = filter.before {
        if sort.by_name() {
            builder
                .push(" AND (")
                .push(name_order)
                .push(",id) ")
                .push(sort.after())
                .push(" (SELECT ")
                .push(name_order)
                .push(",id FROM tags WHERE id=")
                .push_bind(before)
                .push(")");
        } else {
            builder
                .push(" AND id ")
                .push(sort.after())
                .push(" ")
                .push_bind(before);
        }
    }
    if sort.by_name() {
        sort.order(&mut builder, &[name_order, "id"]);
    } else {
        sort.order(&mut builder, &["id"]);
    }
    builder.push(" LIMIT ").push_bind(i64::from(limit + 1));
    builder
        .push(
            "), person_media_counts AS (
               SELECT r.tag_id,
                      count(*) FILTER (WHERE m.kind='video') AS videos,
                      count(*) FILTER (WHERE m.kind='image') AS images
               FROM page p JOIN media_tags r ON r.tag_id=p.id
               JOIN media m ON m.id=r.media_id
               WHERE p.namespace='person' AND m.available
               GROUP BY r.tag_id
             ) SELECT a.*, CASE WHEN a.namespace='album' THEN (",
        )
        .push("SELECT count(*) ")
        .push(ALBUM_PHOTOS)
        .push("a.id")
        .push(
            ") END AS media_count,
             CASE WHEN a.namespace='person' THEN (
               SELECT count(*) FROM tag_links r JOIN tags t ON t.id=r.owner_tag_id
               WHERE r.tag_id=a.id AND t.namespace='album' AND EXISTS (SELECT 1 ",
        )
        .push(ALBUM_PHOTOS)
        .push(
            "t.id)) END AS album_count,
             CASE WHEN a.namespace='person' THEN COALESCE(c.videos,0) END AS video_count,
             CASE WHEN a.namespace='person' THEN COALESCE(c.images,0) END AS image_count
             FROM page a LEFT JOIN person_media_counts c ON c.tag_id=a.id",
        );
    if sort.by_name() {
        let name_order = if filter.sort.is_none() {
            "a.name"
        } else {
            "lower(a.name)"
        };
        sort.order(&mut builder, &[name_order, "a.id"]);
    } else {
        sort.order(&mut builder, &["a.id"]);
    }
    let mut items: Vec<DirectoryEntry> = builder.build_query_as().fetch_all(&state.db).await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|item| item.tag.id)
    } else {
        None
    };
    Ok(Page { items, next })
}

pub async fn options(state: &State, filter: Filter) -> sqlx::Result<Options> {
    async fn group(state: &State, needle: &str, namespace: &str) -> sqlx::Result<Vec<Term>> {
        sqlx::query_as(
            "SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags
             WHERE (($2 = '*' AND namespace NOT IN ('person','album')) OR namespace=$2)
               AND (name ILIKE $1 OR namespace||'::'||name ILIKE $1)
             ORDER BY name,id LIMIT 100",
        )
        .bind(needle)
        .bind(namespace)
        .fetch_all(&state.db)
        .await
    }
    let needle = pattern(filter.q.as_deref().unwrap_or(""));
    let (people, albums, tags) = tokio::try_join!(
        group(state, &needle, "person"),
        group(state, &needle, "album"),
        group(state, &needle, "*"),
    )?;
    Ok(Options {
        people,
        albums,
        tags,
    })
}

pub async fn get_tag(state: &State, id: i64) -> sqlx::Result<Term> {
    sqlx::query_as(
        "SELECT id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order FROM tags WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await
}

pub fn tag_parts(input: &str) -> Option<(String, &str)> {
    let (namespace, name) = input.trim().split_once("::").unwrap_or(("", input.trim()));
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 120
        || name.chars().any(char::is_control)
        || name.contains("::")
        || namespace.len() > 32
        || !namespace
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return None;
    }
    Some((namespace.to_ascii_lowercase(), name))
}

async fn upsert_tag(
    connection: &mut PgConnection,
    namespace: &str,
    name: &str,
) -> sqlx::Result<Term> {
    sqlx::query_as(
        "INSERT INTO tags(namespace,name,tag_key) VALUES($1,$2,$3)
         ON CONFLICT(namespace,tag_key) DO UPDATE SET tag_key=excluded.tag_key
         RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
    )
    .bind(namespace)
    .bind(name)
    .bind(format!("name:{}", name.to_lowercase()))
    .fetch_one(connection)
    .await
}

pub async fn create_person(state: &State, name: &str) -> sqlx::Result<Term> {
    upsert_tag(&mut *state.db.acquire().await?, "person", name).await
}

pub async fn create_tag(state: &State, namespace: &str, name: &str) -> sqlx::Result<Term> {
    upsert_tag(&mut *state.db.acquire().await?, namespace, name).await
}

pub fn normalize_description(input: &str) -> Option<&str> {
    let text = input.trim();
    (!text.contains('\0') && text.chars().count() <= 4000).then_some(text)
}

pub async fn describe(state: &State, id: i64, description: Option<&str>) -> sqlx::Result<Term> {
    sqlx::query_as(
        "UPDATE tags SET description=$2 WHERE id=$1
         RETURNING id,name,namespace,COALESCE(description,lua_description) AS description,source_path,manual_order",
    )
    .bind(id)
    .bind(description)
    .fetch_one(&state.db)
    .await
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
    let (table, owner, links) = target.relations();
    let person = match target {
        Target::Asset => "a.person_id",
        Target::Album => "a.source_person_id",
    };
    let sql = format!(
        "SELECT (SELECT (to_jsonb(p) - 'lua_description') ||
                   jsonb_build_object('description', COALESCE(p.description,p.lua_description))
                 FROM tags p WHERE p.id={person}) AS inferred_person,
         COALESCE((SELECT jsonb_agg((to_jsonb(t) - 'lua_description') ||
                   jsonb_build_object('description', COALESCE(t.description,t.lua_description)) ORDER BY t.name)
                 FROM {links} m JOIN tags t ON t.id=m.tag_id
           WHERE m.{owner}=a.id AND t.namespace='person' AND NOT m.imported),'[]') AS people,
         COALESCE((SELECT jsonb_agg(jsonb_build_object('id',t.id,'name',t.name,
           'namespace',t.namespace,'imported',m.imported) ORDER BY t.namespace,t.name)
           FROM {links} m JOIN tags t ON t.id=m.tag_id
           WHERE m.{owner}=a.id AND t.namespace<>'person'),'[]') AS tags
         FROM {table} a WHERE a.id=$1",
    );
    sqlx::query_as(&sql).bind(id).fetch_one(&state.db).await
}

pub async fn label(state: &State, target: Target, id: i64, label: Label) -> sqlx::Result<Labels> {
    let (table, owner, links) = target.relations();
    let mut transaction = state.db.begin().await?;
    let exists = format!("SELECT id FROM {table} WHERE id=$1");
    sqlx::query_scalar::<_, i64>(&exists)
        .bind(id)
        .fetch_one(&mut *transaction)
        .await?;
    if let Some(person) = label.person_id {
        sqlx::query_scalar::<_, i64>("SELECT id FROM tags WHERE id=$1 AND namespace='person'")
            .bind(person)
            .fetch_one(&mut *transaction)
            .await?;
    }
    let tag = match label.tag.as_deref().and_then(tag_parts) {
        Some((namespace, name)) if !label.remove => {
            Some(upsert_tag(&mut transaction, &namespace, name).await?.id)
        }
        _ => label.tag_id,
    };
    let query = if label.remove {
        format!("DELETE FROM {links} WHERE {owner}=$1 AND tag_id=$2 AND NOT imported")
    } else if matches!(target, Target::Asset) {
        "INSERT INTO media_tags(media_id,tag_id) VALUES ($1,$2)
         ON CONFLICT(media_id,tag_id) DO UPDATE SET imported=false,lua_managed=false
         WHERE media_tags.lua_managed"
            .into()
    } else {
        format!("INSERT INTO {links} ({owner},tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
    };
    for tag in label.person_id.into_iter().chain(tag) {
        if matches!(target, Target::Album) && tag == id {
            continue;
        }
        sqlx::query(&query)
            .bind(id)
            .bind(tag)
            .execute(&mut *transaction)
            .await?;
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
    let media_count: i64 = sqlx::query_scalar("SELECT count(*) FROM media WHERE id=ANY($1)")
        .bind(media_ids)
        .fetch_one(&mut *transaction)
        .await?;
    let tag_count: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE id=ANY($1)")
        .bind(&tag_ids)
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
    let query = if remove {
        "DELETE FROM media_tags WHERE media_id=ANY($1) AND tag_id=ANY($2) AND NOT imported"
    } else {
        "INSERT INTO media_tags(media_id,tag_id)
         SELECT m.id,t.id FROM unnest($1::bigint[]) m(id)
         CROSS JOIN unnest($2::bigint[]) t(id)
         ORDER BY m.id,t.id
         ON CONFLICT(media_id,tag_id) DO UPDATE SET imported=false,lua_managed=false
         WHERE media_tags.lua_managed"
    };
    let result = sqlx::query(query)
        .bind(media_ids)
        .bind(&tag_ids)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::tag_parts;

    #[test]
    fn normalizes_namespace_and_preserves_display_name() {
        assert_eq!(
            tag_parts("  PERSON_2::  Renée Example  "),
            Some(("person_2".into(), "Renée Example"))
        );
        assert_eq!(tag_parts("  Outdoor  "), Some((String::new(), "Outdoor")));
    }

    #[test]
    fn rejects_invalid_tags() {
        for input in [
            "",
            "person:: ",
            "person::a::b",
            "two words::Ada",
            "bad!::Ada",
            "a\nb",
        ] {
            assert_eq!(tag_parts(input), None, "{input:?}");
        }
    }

    #[test]
    fn enforces_namespace_and_unicode_name_limits() {
        let namespace = "a".repeat(32);
        let name = "é".repeat(120);
        assert!(tag_parts(&format!("{namespace}::{name}")).is_some());
        assert!(tag_parts(&format!("{namespace}a::{name}")).is_none());
        assert!(tag_parts(&format!("{namespace}::{name}é")).is_none());
    }
}
