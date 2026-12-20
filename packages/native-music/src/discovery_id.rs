//! Discovery IDs are scoped to a provider and an entity. Bare numbers are Deezer only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    Artist,
    Album,
    Track,
}

impl Entity {
    fn prefix(self) -> &'static str {
        match self {
            Self::Artist => "ne-b-",
            Self::Album => "ne-a-",
            Self::Track => "ne-t-",
        }
    }

    pub fn netease(self, number: u64) -> String {
        format!("{}{number}", self.prefix())
    }

    pub fn number(self, id: &str) -> Option<u64> {
        let raw = id.strip_prefix(self.prefix())?;
        let number = raw.parse::<u64>().ok()?;
        (number != 0 && number.to_string() == raw).then_some(number)
    }

    pub fn valid(self, id: &str) -> bool {
        self.number(id).is_some()
            || ((1..=20).contains(&id.len())
                && !id.starts_with('0')
                && id.bytes().all(|b| b.is_ascii_digit()))
    }
}

pub fn recording_key(id: &str) -> String {
    match Entity::Track.number(id) {
        Some(number) => format!("meowwave/discovery/netease/recording/{number}"),
        None => format!("meowwave/discovery/deezer/recording/{id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_and_validates_identifiers() {
        let key = Entity::Track.netease(42);
        assert!(Entity::Track.valid(&key));
        assert!(!Entity::Album.valid(&key));
        assert!(!Entity::Artist.valid(&key));
        assert_ne!(recording_key("42"), recording_key(&key));
        for invalid in [
            "ne-t-0",
            "ne-t-01",
            "ne-t-+1",
            "ne-t-42?x",
            "ne-t-42/extra",
            "ne-t-18446744073709551616",
        ] {
            assert!(!Entity::Track.valid(invalid));
        }
    }
}
