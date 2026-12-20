use reqwest::Url;

use super::HOST;

const ROOT: &str = "https://downloads.khinsider.com";
const PAGE: &str = "/game-soundtracks/album/";

fn trusted(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= 4096
}

fn decode_safe_segment(segment: &str) -> Option<String> {
    if segment.is_empty() || segment.len() > 512 || matches!(segment, "." | "..") {
        return None;
    }
    fn decode(bytes: &[u8]) -> Option<Vec<u8>> {
        let mut output = Vec::with_capacity(bytes.len());
        let mut iter = bytes.iter().copied();
        while let Some(byte) = iter.next() {
            let value = if byte == b'%' {
                let hex = |b: u8| (b as char).to_digit(16).map(|v| v as u8);
                hex(iter.next()?)? * 16 + hex(iter.next()?)?
            } else {
                byte
            };
            if value.is_ascii_control() || matches!(value, b'/' | b'\\' | b'?' | b'#') {
                return None;
            }
            output.push(value);
        }
        Some(output)
    }
    let first = decode(segment.as_bytes())?;
    let last = if first.contains(&b'%') {
        decode(&first)?
    } else {
        first
    };
    if last.contains(&b'%') || matches!(last.as_slice(), b"." | b"..") {
        return None;
    }
    String::from_utf8(last).ok()
}

fn safe_segment(segment: &str) -> bool {
    decode_safe_segment(segment).is_some()
}

fn slug(slug: &str) -> bool {
    (1..=240).contains(&slug.len())
        && slug
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub fn search_page(query: &str) -> Option<Url> {
    let query = query.trim();
    if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return None;
    }
    let mut url = Url::parse(&format!("{ROOT}/search")).ok()?;
    url.query_pairs_mut().append_pair("search", query);
    Some(url)
}

pub fn album_page(album: &str) -> Option<Url> {
    if !slug(album) {
        return None;
    }
    Url::parse(&format!("{ROOT}{PAGE}{album}")).ok()
}

pub(super) fn album_slug(url: &Url) -> Option<&str> {
    let album = url.path().strip_prefix(PAGE)?;
    (trusted(url) && url.host_str() == Some(HOST) && url.query().is_none() && slug(album))
        .then_some(album)
}

/// A stable track-page locator. An ephemeral CDN URL is never a source identifier.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SongPage {
    album: String,
    file: String,
}

impl SongPage {
    pub fn parse(url: &Url) -> Option<Self> {
        let (album, file) = url.path().strip_prefix(PAGE)?.split_once('/')?;
        if !trusted(url)
            || url.host_str() != Some(HOST)
            || url.query().is_some()
            || !slug(album)
            || album.len() + file.len() + 1 > 213
            || !safe_segment(file)
        {
            return None;
        }
        let extension = file.rsplit_once('.')?.1;
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus"
        ) {
            return None;
        }
        Some(Self {
            album: album.into(),
            file: file.replace(',', "%2C"),
        })
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let url = Url::parse(&format!("{ROOT}{PAGE}{key}")).ok()?;
        let page = Self::parse(&url)?;
        (page.key() == key).then_some(page)
    }

    pub fn album(&self) -> &str {
        &self.album
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.album, self.file)
    }

    pub(super) fn matches_file(&self, url: &Url) -> bool {
        fn stem(file: &str) -> Option<String> {
            use unicode_normalization::UnicodeNormalization;
            let file = decode_safe_segment(file)?;
            let (stem, _) = file.rsplit_once('.')?;
            Some(stem.nfkc().flat_map(char::to_lowercase).collect())
        }
        let expected = stem(&self.file);
        let actual = url.path().rsplit('/').next().and_then(stem);
        expected.is_some() && expected == actual
    }

    pub fn url(&self) -> Url {
        // Values are opaque outside this module's checked constructors.
        Url::parse(&format!("{ROOT}{PAGE}{}", self.key())).expect("validated song page")
    }
}

pub(super) fn page_allowed(url: &Url) -> bool {
    if !trusted(url) || url.host_str() != Some(HOST) {
        return false;
    }
    if url.path() != "/search" {
        return album_slug(url).is_some() || SongPage::parse(url).is_some();
    }
    let values: Vec<_> = url.query_pairs().collect();
    matches!(&values[..], [(key, query)] if key == "search" && search_page(query).as_ref() == Some(url))
}

fn cdn(url: &Url) -> bool {
    let allowed = ["vgmsite.com", "vgmtreasurechest.com"]
        .iter()
        .any(|domain| {
            url.host_str().is_some_and(|host| {
                host == *domain
                    || host
                        .strip_suffix(domain)
                        .and_then(|prefix| prefix.strip_suffix('.'))
                        .is_some_and(|host| {
                            !host.is_empty()
                                && host.len() <= 63
                                && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        })
            })
        });
    trusted(url)
        && url.query().is_none()
        && allowed
        && url
            .path()
            .strip_prefix("/soundtracks/")
            .is_some_and(|path| {
                let count = path.split('/').count();
                (2..=8).contains(&count) && path.split('/').all(safe_segment)
            })
}

pub fn media_url(url: &Url) -> bool {
    cdn(url)
        && url
            .path()
            .rsplit_once('.')
            .is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "mp3" | "flac"))
}

pub fn artwork_url(url: &Url) -> bool {
    cdn(url)
        && url.path().rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp"
            )
        })
}
