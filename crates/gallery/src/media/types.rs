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
