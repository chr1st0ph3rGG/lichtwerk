use super::Variant;
use crate::State;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool};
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
        quality: 85,
    },
    large: Options {
        format: Format::Webp,
        quality: 92,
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

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Progress {
    pub generated: i64,
    pub missing: i64,
    pub total: i64,
    pub queued: i64,
    pub failed: i64,
    pub percent: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ProgressGroups {
    pub grid: Progress,
    pub large: Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PreviewMonitor {
    pub persistent_bytes: i64,
    pub large_bytes: i64,
    pub progress: ProgressGroups,
}

pub fn progress(total: i64, generated: i64, queued: i64, failed: i64) -> Progress {
    let total = total.max(0);
    let generated = generated.clamp(0, total);
    let percent = if total == 0 {
        0.0
    } else {
        ((generated as f64 / total as f64) * 1000.0).round() / 10.0
    };
    Progress {
        generated,
        missing: total - generated,
        total,
        queued: queued.max(0),
        failed: failed.max(0),
        percent,
    }
}

#[derive(FromRow)]
struct MonitorRow {
    grid_total: i64,
    large_total: i64,
    grid_generated: i64,
    large_generated: i64,
    grid_queued: i64,
    grid_failed: i64,
    large_queued: i64,
    large_failed: i64,
    persistent_bytes: i64,
    large_bytes: i64,
}

pub async fn monitor(state: &State) -> sqlx::Result<PreviewMonitor> {
    let grid = profile(&state.db, "grid").await?;
    let large = profile(&state.db, "large").await?;
    let grid_suffix = grid.file_suffix();
    let large_suffix = large.file_suffix();
    let row: MonitorRow = sqlx::query_as(
        "WITH totals AS (
           SELECT count(*)::bigint AS grid_total,
                  count(*) FILTER (WHERE kind='image')::bigint AS large_total
           FROM media WHERE available
         ), generated AS (
           SELECT
             count(DISTINCT c.media_id) FILTER (
               WHERE ((c.variant='grid' AND m.kind='image')
                   OR (c.variant='video-start' AND m.kind='video'))
                 AND c.file_suffix=$1
             )::bigint AS grid_generated,
             count(*) FILTER (
               WHERE c.variant='large' AND m.kind='image' AND c.file_suffix=$2
             )::bigint AS large_generated
           FROM cached_previews c
           JOIN media m ON m.id=c.media_id AND m.version=c.version AND m.available
           WHERE ((c.variant='grid' AND m.kind='image')
               OR (c.variant='video-start' AND m.kind='video')
               OR (c.variant='large' AND m.kind='image'))
             AND c.file_suffix IN ($1,$2)
         ), jobs AS (
           SELECT
             count(*) FILTER (
               WHERE ((p.variant='grid' AND m.kind='image')
                   OR (p.variant='video-start' AND m.kind='video'))
                 AND p.attempts<3
             )::bigint AS grid_queued,
             count(*) FILTER (
               WHERE ((p.variant='grid' AND m.kind='image')
                   OR (p.variant='video-start' AND m.kind='video'))
                 AND p.attempts>=3
             )::bigint AS grid_failed,
             count(*) FILTER (
               WHERE p.variant='large' AND m.kind='image' AND p.attempts<3
             )::bigint AS large_queued,
             count(*) FILTER (
               WHERE p.variant='large' AND m.kind='image' AND p.attempts>=3
             )::bigint AS large_failed
           FROM previews p
           JOIN media m ON m.id=p.media_id AND m.version=p.version AND m.available
           WHERE (p.variant='grid' AND m.kind='image')
              OR (p.variant='video-start' AND m.kind='video')
              OR (p.variant='large' AND m.kind='image')
         ), usage AS (
           SELECT
             COALESCE(sum(bytes) FILTER (WHERE variant IN ('grid','video-start')),0)::bigint AS persistent_bytes,
             COALESCE(sum(bytes) FILTER (WHERE variant='large'),0)::bigint AS large_bytes
           FROM cached_previews
         )
         SELECT totals.grid_total,totals.large_total,
                generated.grid_generated,generated.large_generated,
                jobs.grid_queued,jobs.grid_failed,jobs.large_queued,jobs.large_failed,
                usage.persistent_bytes,usage.large_bytes
         FROM totals CROSS JOIN generated CROSS JOIN jobs CROSS JOIN usage",
    )
    .bind(&grid_suffix)
    .bind(&large_suffix)
    .fetch_one(&state.db)
    .await?;
    Ok(PreviewMonitor {
        persistent_bytes: row.persistent_bytes,
        large_bytes: row.large_bytes,
        progress: ProgressGroups {
            grid: progress(
                row.grid_total,
                row.grid_generated,
                row.grid_queued,
                row.grid_failed,
            ),
            large: progress(
                row.large_total,
                row.large_generated,
                row.large_queued,
                row.large_failed,
            ),
        },
    })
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

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_SETTINGS, EnvOverrides, FieldOverrides, Format, Options, Settings, progress,
    };
    use std::str::FromStr;

    #[test]
    fn defaults_use_webp_with_updated_qualities() {
        assert_eq!(
            DEFAULT_SETTINGS,
            super::Settings {
                grid: Options {
                    format: Format::Webp,
                    quality: 85,
                },
                large: Options {
                    format: Format::Webp,
                    quality: 92,
                },
            }
        );
    }

    #[test]
    fn progress_calculates_percentage_and_missing_counts_with_bounds() {
        let example = progress(24_500, 18_423, 0, 0);
        assert_eq!(example.generated, 18_423);
        assert_eq!(example.missing, 6_077);
        assert_eq!(example.total, 24_500);
        assert_eq!(example.percent, 75.2);

        let empty = progress(0, 0, 0, 0);
        assert_eq!(empty.percent, 0.0);
        assert_eq!(empty.missing, 0);

        let complete = progress(10, 10, 0, 0);
        assert_eq!(complete.percent, 100.0);
        assert_eq!(complete.missing, 0);

        let clamped = progress(10, 12, -2, -3);
        assert_eq!(clamped.generated, 10);
        assert_eq!(clamped.missing, 0);
        assert_eq!(clamped.percent, 100.0);
        assert_eq!(clamped.queued, 0);
        assert_eq!(clamped.failed, 0);
    }

    #[test]
    fn progress_distinguishes_queued_and_failed_jobs_from_generated_total() {
        let pending = progress(20, 12, 4, 2);
        assert_eq!(pending.generated, 12);
        assert_eq!(pending.missing, 8);
        assert_eq!(pending.queued, 4);
        assert_eq!(pending.failed, 2);
        assert_eq!(pending.percent, 60.0);
    }

    #[test]
    fn parses_format_aliases_case_insensitively_and_maps_extensions() {
        for (text, format) in [
            ("jpg", Format::Jpeg),
            (" JPEG ", Format::Jpeg),
            ("WebP", Format::Webp),
            ("avif", Format::Avif),
        ] {
            assert_eq!(Format::from_str(text), Ok(format), "{text:?}");
        }
        for text in ["png", "", "jpeg2000"] {
            assert_eq!(Format::from_str(text), Err(()), "{text:?}");
        }
        assert_eq!(Format::Jpeg.extension(), "jpg");
        assert_eq!(Format::Webp.extension(), "webp");
        assert_eq!(Format::Avif.extension(), "avif");
    }

    #[test]
    fn validates_settings_and_applies_partial_environment_overrides() {
        let settings = Settings {
            grid: Options {
                format: Format::Webp,
                quality: 85,
            },
            large: Options {
                format: Format::Webp,
                quality: 92,
            },
        };
        assert!(settings.valid());
        let jpeg_large = Settings {
            large: Options {
                format: Format::Jpeg,
                quality: 92,
            },
            ..settings
        };
        assert!(!jpeg_large.valid());
        for quality in [0, 101] {
            let invalid_grid = Settings {
                grid: Options {
                    format: Format::Webp,
                    quality,
                },
                ..settings
            };
            assert!(!invalid_grid.valid(), "{quality}");
        }

        let overrides = EnvOverrides {
            grid: FieldOverrides {
                format: Some(Format::Avif),
                quality: None,
            },
            large: FieldOverrides {
                format: None,
                quality: Some(100),
            },
        };
        assert_eq!(
            overrides.apply(&settings),
            Settings {
                grid: Options {
                    format: Format::Avif,
                    quality: 85,
                },
                large: Options {
                    format: Format::Webp,
                    quality: 100,
                },
            }
        );
        let view = overrides.view();
        assert!(view.grid.format && !view.grid.quality);
        assert!(!view.large.format && view.large.quality);
    }
}
