use super::Variant;
use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use std::str::FromStr;

pub const GRID_FORMAT_ENV: &str = "GALLERY_PREVIEW_GRID_FORMAT";
pub const GRID_QUALITY_ENV: &str = "GALLERY_PREVIEW_GRID_QUALITY";
pub const LARGE_FORMAT_ENV: &str = "GALLERY_PREVIEW_LARGE_FORMAT";
pub const LARGE_QUALITY_ENV: &str = "GALLERY_PREVIEW_LARGE_QUALITY";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Format {
    Jpeg,
    Webp,
    Avif,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Avif => "avif",
        }
    }
}

impl FromStr for Format {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Ok(Self::Jpeg),
            "webp" => Ok(Self::Webp),
            "avif" => Ok(Self::Avif),
            _ => Err(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Options {
    pub format: Format,
    pub quality: i16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Settings {
    pub grid: Options,
    pub large: Options,
}

pub const DEFAULT_SETTINGS: Settings = Settings {
    grid: Options {
        format: Format::Webp,
        quality: 80,
    },
    large: Options {
        format: Format::Webp,
        quality: 88,
    },
};

impl Settings {
    pub fn valid(&self) -> bool {
        self.large.format != Format::Jpeg
            && [&self.grid, &self.large]
                .iter()
                .all(|options| (1..=100).contains(&options.quality))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FieldOverrides {
    pub format: Option<Format>,
    pub quality: Option<i16>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EnvOverrides {
    pub grid: FieldOverrides,
    pub large: FieldOverrides,
}

#[derive(Serialize)]
pub struct OverrideFlags {
    pub format: bool,
    pub quality: bool,
}

#[derive(Serialize)]
pub struct OverrideView {
    pub grid: OverrideFlags,
    pub large: OverrideFlags,
}

impl EnvOverrides {
    pub fn apply(&self, settings: &Settings) -> Settings {
        Settings {
            grid: Options {
                format: self.grid.format.unwrap_or(settings.grid.format),
                quality: self.grid.quality.unwrap_or(settings.grid.quality),
            },
            large: Options {
                format: self.large.format.unwrap_or(settings.large.format),
                quality: self.large.quality.unwrap_or(settings.large.quality),
            },
        }
    }

    pub fn view(&self) -> OverrideView {
        let flags = |overrides: &FieldOverrides| OverrideFlags {
            format: overrides.format.is_some(),
            quality: overrides.quality.is_some(),
        };
        OverrideView {
            grid: flags(&self.grid),
            large: flags(&self.large),
        }
    }
}

pub(super) struct Profile {
    pub format: Format,
    pub quality: i16,
    pub revision: i64,
}

impl Profile {
    pub fn file_suffix(&self) -> String {
        file_suffix(self.revision, self.format)
    }
}

pub(super) fn file_suffix(revision: i64, format: Format) -> String {
    format!("{revision}.{}", format.extension())
}

pub(super) async fn profile(db: &PgPool, name: &str) -> sqlx::Result<Profile> {
    sqlx::query_as!(
        Profile,
        "SELECT format AS \"format: _\", quality, revision FROM preview_profiles WHERE name=$1",
        name
    )
    .fetch_one(db)
    .await
}

pub async fn settings(state: &State) -> sqlx::Result<Settings> {
    let rows = sqlx::query!(
        "SELECT format AS \"format: Format\", quality FROM preview_profiles ORDER BY name"
    )
    .fetch_all(&state.db)
    .await?;
    let [grid, large] = rows.as_slice() else {
        return Err(sqlx::Error::RowNotFound);
    };
    Ok(Settings {
        grid: Options {
            format: grid.format,
            quality: grid.quality,
        },
        large: Options {
            format: large.format,
            quality: large.quality,
        },
    })
}

#[derive(Serialize)]
pub struct CacheUsage {
    pub persistent_bytes: i64,
    pub large_bytes: i64,
}

pub async fn cache_usage(state: &State) -> sqlx::Result<CacheUsage> {
    sqlx::query_as!(
        CacheUsage,
        "SELECT
           COALESCE(sum(bytes) FILTER (WHERE variant IN ('grid','video-start')),0)::bigint AS \"persistent_bytes!\",
           COALESCE(sum(bytes) FILTER (WHERE variant='large'),0)::bigint AS \"large_bytes!\"
         FROM cached_previews WHERE variant IN ('grid','video-start','large')"
    )
    .fetch_one(&state.db)
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheGroup {
    Grid,
    Large,
}

pub async fn clear_cache(state: &State, group: CacheGroup) -> sqlx::Result<()> {
    let (profile_variant, variants, clear_grid): (Variant, &[Variant], bool) = match group {
        CacheGroup::Grid => (
            Variant::Grid,
            &[
                Variant::Grid,
                Variant::VideoStart,
                Variant::VideoMiddle,
                Variant::VideoEnd,
                Variant::Animated,
            ],
            true,
        ),
        CacheGroup::Large => (Variant::Large, &[Variant::Large], false),
    };
    let variants: Vec<_> = variants.iter().map(|variant| variant.as_str()).collect();
    let mut tx = state.db.begin().await?;
    // Take the same profile lock as the publisher and reserve new file names
    // before allowing another worker to publish this group.
    sqlx::query!(
        "UPDATE preview_profiles SET revision=revision+1 WHERE name=$1",
        profile_variant.profile()
    )
    .execute(&mut *tx)
    .await?;
    if clear_grid {
        sqlx::query("UPDATE preview_backfill SET cursor=0,complete=false WHERE singleton")
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query!("DELETE FROM previews WHERE variant=ANY($1)", &variants as _)
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "WITH cleared AS (
           DELETE FROM cached_previews WHERE variant=ANY($1)
           RETURNING media_id,version,variant,file_suffix
         )
         INSERT INTO retired_previews(media_id,version,variant,file_suffix)
         SELECT media_id,version,variant,file_suffix FROM cleared ON CONFLICT DO NOTHING",
        &variants as _
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

pub async fn apply_env(state: &State) -> sqlx::Result<()> {
    let current = settings(state).await?;
    save(state, &current).await
}

pub async fn save(state: &State, settings: &Settings) -> sqlx::Result<()> {
    let settings = state.settings.preview_overrides.apply(settings);
    let mut tx = state.db.begin().await?;
    let grid = update(&mut tx, "grid", &settings.grid).await?;
    let large = update(&mut tx, "large", &settings.large).await?;
    if grid.is_some() {
        sqlx::query("UPDATE preview_backfill SET cursor=0,complete=false WHERE singleton")
            .execute(&mut *tx)
            .await?;
    }
    if grid.is_some() || large.is_some() {
        sqlx::query!(
            "UPDATE previews SET attempts=0,next_at=now(),error=NULL,lease=NULL
             WHERE ($1 AND variant IN ('grid','video-start','video-middle','video-end'))
                OR ($2 AND variant='large')",
            grid.is_some(),
            large.is_some()
        )
        .execute(&mut *tx)
        .await?;
    }
    if let Some(revision) = grid {
        let suffix = file_suffix(revision, settings.grid.format);
        // Existing thumbnails remain readable while new versions are queued.
        sqlx::query!(
            "INSERT INTO previews(media_id,version,variant)
             SELECT c.media_id,c.version,c.variant FROM cached_previews c
             JOIN media m ON m.id=c.media_id AND m.version=c.version AND m.available
             WHERE c.variant IN ('grid','video-start') AND c.file_suffix<>$1
             ON CONFLICT DO NOTHING",
            &suffix
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

async fn update(db: &mut PgConnection, name: &str, options: &Options) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar!(
        "UPDATE preview_profiles SET format=$2,quality=$3,revision=revision+1
         WHERE name=$1 AND (format,quality)<>($2,$3) RETURNING revision",
        name,
        options.format as _,
        options.quality
    )
    .fetch_optional(db)
    .await
}
