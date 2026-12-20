//! Discovery IDs are scoped to a provider and an entity. Bare numbers are Deezer only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    Artist,
    Album,
    Track,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopedProvider {
    Bandcamp,
    Netease,
    Monochrome,
    Khinsider,
}

impl Entity {
    fn kind(self) -> &'static str {
        match self {
            Self::Artist => "b-",
            Self::Album => "a-",
            Self::Track => "t-",
        }
    }

    pub fn bandcamp(self, number: u64) -> String {
        format!("bc-{}{number}", self.kind())
    }

    pub fn netease(self, number: u64) -> String {
        format!("ne-{}{number}", self.kind())
    }

    pub fn bandcamp_number(self, id: &str) -> Option<u64> {
        self.number(id.strip_prefix("bc-")?)
    }

    pub fn netease_number(self, id: &str) -> Option<u64> {
        self.number(id.strip_prefix("ne-")?)
    }

    pub fn monochrome(self, number: u64) -> String {
        format!("mc-{}{number}", self.kind())
    }

    pub fn monochrome_number(self, id: &str) -> Option<u64> {
        self.number(id.strip_prefix("mc-")?)
    }

    fn number(self, id: &str) -> Option<u64> {
        let raw = id.strip_prefix(self.kind())?;
        let number = raw.parse::<u64>().ok()?;
        (number != 0 && number.to_string() == raw).then_some(number)
    }

    pub fn khinsider_key(self, id: &str) -> Option<&str> {
        match self {
            Self::Artist => None,
            Self::Album => {
                let key = id.strip_prefix("kh-a-")?;
                crate::khinsider::album_page(key).map(|_| key)
            }
            Self::Track => {
                let key = id.strip_prefix("kh-t-")?;
                crate::khinsider::SongPage::from_key(key).map(|_| key)
            }
        }
    }

    pub fn scoped(self, id: &str) -> Option<ScopedProvider> {
        if self.bandcamp_number(id).is_some() {
            Some(ScopedProvider::Bandcamp)
        } else if self.netease_number(id).is_some() {
            Some(ScopedProvider::Netease)
        } else if self.monochrome_number(id).is_some() {
            Some(ScopedProvider::Monochrome)
        } else if self.khinsider_key(id).is_some() {
            Some(ScopedProvider::Khinsider)
        } else {
            None
        }
    }

    pub fn valid(self, id: &str) -> bool {
        self.scoped(id).is_some()
            || ((1..=20).contains(&id.len())
                && !id.starts_with('0')
                && id.bytes().all(|b| b.is_ascii_digit()))
    }
}

pub fn recording_key(id: &str) -> String {
    let track = Entity::Track;
    if let Some(number) = track.bandcamp_number(id) {
        format!("meowwave/discovery/bandcamp/recording/{number}")
    } else if let Some(number) = track.netease_number(id) {
        format!("meowwave/discovery/netease/recording/{number}")
    } else if let Some(number) = track.monochrome_number(id) {
        format!("meowwave/discovery/monochrome/recording/{number}")
    } else if let Some(key) = track.khinsider_key(id) {
        format!("meowwave/discovery/khinsider/recording/{key}")
    } else {
        format!("meowwave/discovery/deezer/recording/{id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_and_validates_identifiers() {
        let bc = Entity::Track.bandcamp(42);
        let ne = Entity::Track.netease(42);
        assert_ne!(recording_key(&bc), recording_key(&ne));
        assert_eq!(Entity::Track.bandcamp_number(&ne), None);
        assert_eq!(Entity::Track.netease_number(&bc), None);
        for key in [&bc, &ne] {
            assert!(Entity::Track.valid(key));
            assert!(!Entity::Album.valid(key));
            assert!(!Entity::Artist.valid(key));
            assert_ne!(recording_key("42"), recording_key(key));
        }
        for prefix in ["bc-t-", "ne-t-"] {
            for invalid in ["0", "01", "+1", "42?x", "42/extra", "18446744073709551616"] {
                assert!(!Entity::Track.valid(&format!("{prefix}{invalid}")));
            }
        }
    }
}
