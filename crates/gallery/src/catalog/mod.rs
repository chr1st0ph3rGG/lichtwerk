mod albums;
mod directory;
mod labels;
mod media;
mod sites;

use crate::media::MediaKind;
use base64::Engine as _;
use serde::{Deserialize, Serialize, de::Error as _};
use sqlx::{Postgres, QueryBuilder};

pub use albums::{
    Album, AlbumDetail, AlbumTagGroup, album_detail, album_has_sites, album_in_site, album_tags,
    albums, site_album_detail,
};
pub use directory::{
    DirectoryEntry, Options, Term, create_person, create_tag, delete_tag, directory, get_tag,
    normalize_description, options, tag_parts, update_tag,
};
pub use labels::{Label, Labels, Target, bulk_label, label, labels};
pub use media::{Asset, media};
pub use sites::{SiteEntry, site, site_albums, sites};

/// Position where a paged list continues. Each list kind emits and accepts
/// only its own cursor variants; on the API the cursor travels as URL-safe
/// base64 so callers treat it as an opaque string instead of a signed id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    /// An album card of the album overview, addressed by its tag id. Used for
    /// site-less albums and for lists where the site is already fixed by the
    /// route.
    Album(i64),
    /// A site-associated album card, addressed by its site and tag id.
    SiteAlbum(i64, i64),
    /// A standalone video card of the album overview, addressed by its media id.
    Video(i64),
    /// A row of the media list, addressed by its media id.
    Media(i64),
    /// A row of the tag directory, addressed by its tag id.
    Tag(i64),
    /// A row of the site directory, addressed by its tag id.
    Site(i64),
}

impl Cursor {
    pub fn encode(self) -> String {
        let text = match self {
            Self::Album(id) => format!("a{id}"),
            Self::SiteAlbum(site, album) => format!("b{site}:{album}"),
            Self::Video(id) => format!("v{id}"),
            Self::Media(id) => format!("m{id}"),
            Self::Tag(id) => format!("t{id}"),
            Self::Site(id) => format!("s{id}"),
        };
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text)
    }

    /// Reverses [`Self::encode`], rejecting anything that is not a cursor
    /// this API issued.
    pub fn decode(value: &str) -> Option<Self> {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .ok()?;
        let text = std::str::from_utf8(&bytes).ok()?;
        let (kind, rest) = text.split_at_checked(1)?;
        let parse = |value: &str| value.parse::<i64>().ok().filter(|id| *id > 0);
        match kind {
            "a" => Some(Self::Album(parse(rest)?)),
            "b" => {
                let (site, album) = rest.split_once(':')?;
                Some(Self::SiteAlbum(parse(site)?, parse(album)?))
            }
            "v" => Some(Self::Video(parse(rest)?)),
            "m" => Some(Self::Media(parse(rest)?)),
            "t" => Some(Self::Tag(parse(rest)?)),
            "s" => Some(Self::Site(parse(rest)?)),
            _ => None,
        }
    }

    /// Media id for [`Self::Media`] cursors; other kinds belong to other lists.
    pub fn media_id(self) -> Option<i64> {
        match self {
            Self::Media(id) => Some(id),
            _ => None,
        }
    }

    /// Tag id for [`Self::Tag`] cursors; other kinds belong to other lists.
    #[allow(dead_code)]
    pub fn tag_id(self) -> Option<i64> {
        match self {
            Self::Tag(id) => Some(id),
            _ => None,
        }
    }

    /// Tag id for [`Self::Site`] cursors; other kinds belong to other lists.
    pub fn site_id(self) -> Option<i64> {
        match self {
            Self::Site(id) => Some(id),
            _ => None,
        }
    }

    /// Tag id for [`Self::Album`] cursor rows.
    pub fn album_id(self) -> Option<i64> {
        match self {
            Self::Album(id) => Some(id),
            _ => None,
        }
    }

    /// Tag id for any cursor addressing an album row in a directory.
    pub fn directory_tag_id(self) -> Option<i64> {
        match self {
            Self::Tag(id) | Self::Album(id) | Self::SiteAlbum(_, id) => Some(id),
            _ => None,
        }
    }

    /// Passes album overview cursors through and rejects other kinds.
    pub fn into_album_page(self) -> Option<Self> {
        matches!(self, Self::Album(_) | Self::SiteAlbum(..) | Self::Video(_)).then_some(self)
    }
}

impl Serialize for Cursor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.encode())
    }
}

impl<'de> Deserialize<'de> for Cursor {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::decode(&value).ok_or_else(|| D::Error::custom("invalid page cursor"))
    }
}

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

/// Failure of a paged catalog query. A cursor whose anchor row disappeared
/// between pages is reported explicitly instead of yielding an empty page,
/// so callers can reload the list rather than silently stopping at a boundary.
#[derive(Debug)]
pub enum PageError {
    Database(sqlx::Error),
    StaleCursor,
}

impl From<sqlx::Error> for PageError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct Filter {
    pub cursor: Option<Cursor>,
    pub sort: Option<Sort>,
    pub person: Option<i64>,
    pub album: Option<i64>,
    pub gallery: Option<i64>,
    pub site: Option<i64>,
    pub kind: Option<KindFilter>,
    pub tags: Option<String>,
    pub q: Option<String>,
    pub scope: Option<String>,
    pub namespace: Option<String>,
    pub initial: Option<char>,
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum KindFilter {
    Known(MediaKind),
    Unknown(serde::de::IgnoredAny),
}

#[derive(Serialize)]
pub struct Page<T> {
    items: Vec<T>,
    next: Option<Cursor>,
}

fn add_common_filters(builder: &mut QueryBuilder<'_, Postgres>, filter: &Filter, target: Target) {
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
    for id in selected {
        builder
            .push(format!(
                " AND a.id IN (SELECT {owner} FROM {links} WHERE tag_id="
            ))
            .push_bind(id)
            .push(")");
    }
}

fn add_filters(builder: &mut QueryBuilder<'_, Postgres>, filter: &Filter, target: Target) {
    add_common_filters(builder, filter, target);
    if let Some(id) = filter.person {
        match target {
            Target::Asset => {
                // A person is a typed media-tag edge, never a Site. Using the
                // generic assignment view here needlessly queries media again.
                builder
                    .push(
                        " AND a.id IN (SELECT media_id FROM media_tags
                         WHERE tag_namespace='person' AND tag_id=",
                    )
                    .push_bind(id)
                    .push(")");
            }
            Target::Album => {
                builder
                    .push(" AND a.id IN (SELECT owner_tag_id FROM tag_links WHERE tag_id=")
                    .push_bind(id)
                    .push(")");
            }
        }
    }
}

/// The album tag is the card identity, including its optional Site.
pub(super) fn push_album_cards<'a>(
    builder: &mut QueryBuilder<'a, Postgres>,
    person: Option<i64>,
    site: Option<i64>,
    include_standalone: bool,
) {
    if let Some(person) = person {
        // Start with this person's actual edges, rather than evaluating a
        // correlated person-membership test for every album in the catalog.
        // UNION merges derived photo membership and both direct label paths.
        builder
            .push(
                "person_albums AS MATERIALIZED (
                   SELECT ar.tag_id AS album_id
                   FROM media_tags pr
                   JOIN media m ON m.id=pr.media_id AND m.available AND m.kind='image'
                   JOIN media_tags ar ON ar.media_id=pr.media_id AND ar.tag_namespace='album'
                   WHERE pr.tag_namespace='person' AND pr.tag_id=",
            )
            .push_bind(person)
            .push(
                " UNION
                  SELECT l.owner_tag_id FROM tag_links l
                  WHERE l.owner_namespace='album' AND l.tag_id=",
            )
            .push_bind(person)
            .push(
                " UNION
                  SELECT l.tag_id FROM tag_links l
                  WHERE l.tag_namespace='album' AND l.owner_tag_id=",
            )
            .push_bind(person)
            .push(
                "), cards AS (
                   SELECT a.id AS album_id,a.site_id FROM person_albums pa
                   JOIN tags a ON a.id=pa.album_id AND a.namespace='album'
                   WHERE true",
            );
    } else {
        builder.push(
            "cards AS (
               SELECT a.id AS album_id,a.site_id FROM tags a
               WHERE a.namespace='album'",
        );
    }
    if let Some(site) = site {
        builder.push(" AND a.site_id=").push_bind(site);
    } else if !include_standalone {
        builder.push(" AND a.site_id IS NOT NULL");
    }
    if person.is_some() {
        // Explicitly linked albums must still contain an available photo.
        // A scalar LIMIT 1 keeps this an indexed existence probe per candidate.
        builder.push(
            " AND (SELECT 1 FROM media_tags ar JOIN media m ON m.id=ar.media_id
                   WHERE ar.tag_id=a.id AND m.available AND m.kind='image' LIMIT 1)=1)",
        );
    } else {
        // Keep the unfiltered first-page path unchanged.
        builder.push(
            " AND EXISTS (
               SELECT 1 FROM media_tags ar JOIN media m ON m.id=ar.media_id
               WHERE ar.tag_id=a.id AND m.available AND m.kind='image'))",
        );
    }
}

/// Available photo memberships of a concrete album, aliased c.
pub(super) const ALBUM_CARD_COUNT: &str = "(SELECT count(*) FROM media_tags r JOIN media m ON m.id=r.media_id \
      WHERE m.available AND m.kind='image' AND r.tag_id=c.id)";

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

#[cfg(test)]
mod tests {
    use super::Cursor;
    use base64::Engine as _;

    #[test]
    fn cursors_round_trip_through_url_safe_base64() {
        for cursor in [
            Cursor::Album(42),
            Cursor::Video(i64::MAX),
            Cursor::Media(1),
            Cursor::Tag(1234567890),
            Cursor::Site(9876543210),
        ] {
            let encoded = cursor.encode();
            assert_eq!(Cursor::decode(&encoded), Some(cursor), "{encoded:?}");
            assert!(
                encoded
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "{encoded:?}"
            );
        }
    }

    #[test]
    fn rejects_cursor_values_the_api_never_issues() {
        let encoded = |text: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
        for value in [
            String::new(),
            "!!!".into(),
            "42".into(),
            encoded(""),
            encoded("42"),
            encoded("x1"),
            encoded("media"),
            encoded("a9223372036854775808"),
        ] {
            assert_eq!(Cursor::decode(&value), None, "{value:?}");
        }
    }
}
