use super::{Fingerprint, Tags};
use lofty::{
    config::{apply_global_options, GlobalOptions, ParseOptions},
    file::{AudioFile, FileType, TaggedFileExt},
    probe::Probe,
    tag::{Accessor, ItemKey},
};
use sha2::{Digest, Sha256};
use std::io::{self, BufReader, Read, Seek, SeekFrom};

struct Budget<'a, R, F> {
    input: R,
    remaining: usize,
    canceled: &'a F,
}

impl<R: Read, F: Fn() -> bool> Read for Budget<'_, R, F> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if (self.canceled)() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.remaining == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let budget = self.remaining.min(bytes.len());
        let len = self.input.read(&mut bytes[..budget])?;
        self.remaining -= len;
        Ok(len)
    }
}
impl<R: Seek, F: Fn() -> bool> Seek for Budget<'_, R, F> {
    fn seek(&mut self, offset: SeekFrom) -> io::Result<u64> {
        self.input.seek(offset)
    }
}

fn clean(value: &str) -> Option<String> {
    let text: String = value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(300)
        .collect();
    (!text.is_empty()).then_some(text)
}

pub(super) fn read(file: impl Read + Seek, canceled: &impl Fn() -> bool) -> Option<Tags> {
    read_inner(file, canceled, true)
}

pub(super) fn read_layout(file: impl Read + Seek) -> Option<Tags> {
    read_inner(file, &|| false, false)
}

fn read_inner(file: impl Read + Seek, canceled: &impl Fn() -> bool, cover: bool) -> Option<Tags> {
    struct Defaults;
    impl Drop for Defaults {
        fn drop(&mut self) {
            apply_global_options(GlobalOptions::default());
        }
    }
    let _guard = Defaults;
    apply_global_options(
        GlobalOptions::new()
            .allocation_limit(8 * 1024 * 1024)
            .preserve_format_specific_items(false),
    );
    let reader = Budget {
        input: BufReader::new(file),
        remaining: 24 * 1024 * 1024,
        canceled,
    };
    let probe = Probe::new(reader).guess_file_type().ok()?;
    match probe.file_type()? {
        FileType::Mpeg
        | FileType::Flac
        | FileType::Mp4
        | FileType::Aac
        | FileType::Opus
        | FileType::Vorbis
        | FileType::Wav => {}
        _ => return None,
    }
    let parsed = probe
        .options(ParseOptions::new().read_cover_art(cover))
        .read()
        .ok()?;
    let millis = u64::try_from(parsed.properties().duration().as_millis())
        .ok()
        .filter(|n| *n != 0);
    millis?;
    let mut row = Tags {
        duration_ms: millis,
        ..Tags::default()
    };
    if let Some(tag) = parsed.primary_tag().or_else(|| parsed.first_tag()) {
        let list = |key| tag.get_strings(key).filter_map(clean).take(32).collect();
        row.title = tag.title().and_then(|s| clean(&s));
        row.album = tag.album().and_then(|s| clean(&s));
        row.artists = list(ItemKey::TrackArtist);
        row.album_artists = list(ItemKey::AlbumArtist);
        row.composers = list(ItemKey::Composer);
        row.year = tag
            .date()
            .map(|date| date.year)
            .filter(|year| (1000..=9999).contains(year));
        row.disc = tag.disk();
        row.track = tag.track();
        row.mbid = tag
            .get_string(ItemKey::MusicBrainzRecordingId)
            .and_then(clean);
        row.isrc = tag.get_string(ItemKey::Isrc).and_then(clean);
        row.cover = tag
            .pictures()
            .iter()
            .find(|p| !p.data().is_empty())
            .map(|picture| Fingerprint {
                bytes: picture.data().len() as u64,
                sha256: super::hex(&Sha256::digest(picture.data())),
            });
    }
    Some(row)
}
