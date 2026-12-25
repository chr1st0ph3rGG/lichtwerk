use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Video,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, sqlx::Type)]
#[serde(rename_all = "kebab-case")]
#[sqlx(type_name = "text", rename_all = "kebab-case")]
pub enum Variant {
    Grid,
    Large,
    VideoStart,
    VideoMiddle,
    VideoEnd,
    // Older releases stored animated WebP files that the cache still evicts.
    Animated,
}

impl FromStr for Variant {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        // The HTTP endpoint accepts only variants that can be generated.
        match value {
            "grid" => Ok(Self::Grid),
            "large" => Ok(Self::Large),
            "video-start" => Ok(Self::VideoStart),
            "video-middle" => Ok(Self::VideoMiddle),
            "video-end" => Ok(Self::VideoEnd),
            _ => Err(()),
        }
    }
}

impl Variant {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Grid => "grid",
            Self::Large => "large",
            Self::VideoStart => "video-start",
            Self::VideoMiddle => "video-middle",
            Self::VideoEnd => "video-end",
            Self::Animated => "animated",
        }
    }

    pub(super) fn legacy_extension(self) -> &'static str {
        match self {
            Self::Grid | Self::Large | Self::VideoStart | Self::VideoMiddle | Self::VideoEnd => {
                "jpg"
            }
            Self::Animated => "webp",
        }
    }

    pub(super) fn profile(self) -> &'static str {
        match self {
            Self::Large => "large",
            Self::Grid | Self::VideoStart | Self::VideoMiddle | Self::VideoEnd | Self::Animated => {
                "grid"
            }
        }
    }

    pub(super) fn persistent(self) -> bool {
        matches!(self, Self::Grid | Self::VideoStart)
    }

    pub fn supports(self, kind: MediaKind) -> bool {
        match kind {
            MediaKind::Image => match self {
                Self::Grid | Self::Large => true,
                Self::VideoStart | Self::VideoMiddle | Self::VideoEnd | Self::Animated => false,
            },
            MediaKind::Video => match self {
                Self::Grid | Self::VideoStart | Self::VideoMiddle | Self::VideoEnd => true,
                Self::Large | Self::Animated => false,
            },
        }
    }

    pub(super) fn video_frame_index(self) -> Option<usize> {
        match self {
            Self::VideoStart => Some(0),
            Self::VideoMiddle => Some(1),
            Self::VideoEnd => Some(2),
            Self::Grid | Self::Large | Self::Animated => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MediaKind, Variant};
    use std::str::FromStr;

    #[test]
    fn parses_generatable_variants_and_rejects_other_names() {
        for (name, variant) in [
            ("grid", Variant::Grid),
            ("large", Variant::Large),
            ("video-start", Variant::VideoStart),
            ("video-middle", Variant::VideoMiddle),
            ("video-end", Variant::VideoEnd),
        ] {
            assert_eq!(Variant::from_str(name), Ok(variant), "{name}");
            assert_eq!(variant.as_str(), name);
        }
        for name in ["animated", "Grid", "", " grid"] {
            assert_eq!(Variant::from_str(name), Err(()), "{name:?}");
        }
        assert_eq!(MediaKind::Image.as_str(), "image");
        assert_eq!(MediaKind::Video.as_str(), "video");
    }

    #[test]
    fn matches_variant_support_to_media_kind() {
        let for_images = [Variant::Grid, Variant::Large];
        let for_videos = [
            Variant::Grid,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
        ];
        for variant in [
            Variant::Grid,
            Variant::Large,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
            Variant::Animated,
        ] {
            assert_eq!(
                variant.supports(MediaKind::Image),
                for_images.contains(&variant),
                "{variant:?}"
            );
            assert_eq!(
                variant.supports(MediaKind::Video),
                for_videos.contains(&variant),
                "{variant:?}"
            );
        }
    }

    #[test]
    fn maps_profile_extension_persistence_and_video_frame_index() {
        let profile = |variant: Variant| variant.profile();
        assert_eq!(profile(Variant::Large), "large");
        for variant in [
            Variant::Grid,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
            Variant::Animated,
        ] {
            assert_eq!(profile(variant), "grid", "{variant:?}");
        }
        assert_eq!(Variant::Animated.legacy_extension(), "webp");
        for variant in [
            Variant::Grid,
            Variant::Large,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
        ] {
            assert_eq!(variant.legacy_extension(), "jpg", "{variant:?}");
        }
        assert!(Variant::Grid.persistent());
        assert!(Variant::VideoStart.persistent());
        for variant in [
            Variant::Large,
            Variant::VideoMiddle,
            Variant::VideoEnd,
            Variant::Animated,
        ] {
            assert!(!variant.persistent(), "{variant:?}");
        }
        assert_eq!(Variant::VideoStart.video_frame_index(), Some(0));
        assert_eq!(Variant::VideoMiddle.video_frame_index(), Some(1));
        assert_eq!(Variant::VideoEnd.video_frame_index(), Some(2));
        for variant in [Variant::Grid, Variant::Large, Variant::Animated] {
            assert_eq!(variant.video_frame_index(), None, "{variant:?}");
        }
    }
}
