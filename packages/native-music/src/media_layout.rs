//! Pure, backward-compatible naming rules for managed media libraries.
//! Owners still validate untrusted paths, extensions and physical filesystem access.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPolicy {
    Client,
    Storage,
}

const COMPONENT_LIMIT: usize = 64;

fn forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

fn reserved(value: &str) -> bool {
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn internal_name(value: &str) -> bool {
    [
        "audio",
        "artwork",
        "temporary",
        "audio-search-logs",
        "quarantine",
        "incoming",
        "storage.sqlite",
        "storage.lock",
        "storage.sqlite-wal",
        "storage.sqlite-shm",
        "node-credential.json",
    ]
    .iter()
    .any(|name| value.eq_ignore_ascii_case(name))
}

impl LayoutPolicy {
    /// Names are truncated in UTF-16 units, preserving the original Unicode spelling.
    pub fn component(self, value: &str, fallback: &str) -> String {
        let mut result = String::new();
        let mut units = 0;
        for c in value.trim().chars() {
            let c = if forbidden(c) { '_' } else { c };
            units += c.len_utf16();
            if units > COMPONENT_LIMIT {
                break;
            }
            result.push(c);
        }
        let value = result.trim_matches([' ', '.']);
        if value.is_empty() {
            fallback.to_owned()
        } else if reserved(value) || self.is_internal_name(value) {
            format!("_{value}")
        } else {
            value.to_owned()
        }
    }

    /// Storage reserves its own top-level directories and registry filenames.
    pub fn is_internal_name(self, value: &str) -> bool {
        self == Self::Storage && internal_name(value)
    }

    /// Reading existing names is deliberately less restrictive than generating them.
    /// Only Storage's root component additionally needs the internal-name check.
    pub fn valid_component(self, value: &str) -> bool {
        let limit = match self {
            Self::Client => 160,
            Self::Storage => 200,
        };
        !value.is_empty()
            && !value.ends_with([' ', '.'])
            && !value.chars().any(forbidden)
            && !reserved(value)
            && value.encode_utf16().count() <= limit
    }
}

/// Already selected metadata; year and numbering eligibility remain owner policies.
pub struct Placement<'a> {
    pub policy: LayoutPolicy,
    pub artist: &'a str,
    pub album: &'a str,
    pub year: Option<&'a str>,
    pub disc: Option<u32>,
    pub track: Option<u32>,
}

impl Placement<'_> {
    pub fn artist_dir(&self) -> String {
        self.policy.component(self.artist, "Unknown artist")
    }

    pub fn album_dir(&self) -> String {
        let album = self.policy.component(self.album, "Unknown album");
        match self.year {
            Some(year) => format!("{year} - {album}"),
            None => album,
        }
    }

    pub fn album_path(&self, filename: &str) -> String {
        format!("{}/{}/{filename}", self.artist_dir(), self.album_dir())
    }

    /// Client uses a UUID on collision; Storage adds its full digest when registering.
    /// The title fallback is selected by the owner (Untitled or digest prefix).
    pub fn track_path(
        &self,
        title: &str,
        fallback: &str,
        extension: &str,
        collision: Option<&str>,
    ) -> String {
        let title = self.policy.component(title, fallback);
        let stem = match self.track {
            Some(track) => format!("{}-{track:02} - {title}", self.disc.unwrap_or(1)),
            None => title,
        };
        self.album_path(&filename(&stem, extension, collision))
    }

    pub fn cover_path(&self, extension: &str) -> String {
        self.album_path(&cover_filename(extension))
    }

    pub fn artist_path(&self, extension: &str) -> String {
        format!("{}/artist.{extension}", self.artist_dir())
    }
}

/// Client covers use WebP; Storage passes the verified original artwork extension.
pub fn cover_filename(extension: &str) -> String {
    format!("cover.{extension}")
}

fn filename(stem: &str, extension: &str, collision: Option<&str>) -> String {
    match collision {
        Some(suffix) => format!("{stem} [{suffix}].{extension}"),
        None => format!("{stem}.{extension}"),
    }
}

/// Append the owner's collision identity without changing the existing path prefix.
pub fn collision_path(relative: &str, identity: &str) -> Option<String> {
    let (stem, extension) = relative.rsplit_once('.')?;
    Some(filename(stem, extension, Some(identity)))
}

#[cfg(test)]
mod tests;
