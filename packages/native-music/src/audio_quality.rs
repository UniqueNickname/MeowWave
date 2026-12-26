//! Read measured properties of the file's audio stream, without decoding audio
//! or importing any tags, artwork, filenames or provider claims.
use crate::audio_provenance::MeasuredAudio;
use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType},
    iff::wav::{WavFile, WavFormat},
    mp4::{Mp4Codec, Mp4File},
    mpeg::{Layer, MpegFile},
    probe::Probe,
    properties::FileProperties,
};
use std::io::{BufReader, Read, Seek, SeekFrom};

pub fn measure(file: impl Read + Seek) -> Option<MeasuredAudio> {
    let mut reader = BufReader::new(file);
    let size = reader.seek(SeekFrom::End(0)).ok()?;
    if !(1..=512 * 1024 * 1024).contains(&size) {
        return None;
    }
    reader.seek(SeekFrom::Start(0)).ok()?;
    let kind = Probe::new(&mut reader)
        .guess_file_type()
        .ok()?
        .file_type()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let opts = ParseOptions::new().read_tags(false).read_cover_art(false);
    let (container, codec, properties) = match kind {
        FileType::Mpeg => {
            let audio = MpegFile::read_from(&mut reader, opts).ok()?;
            let props = audio.properties();
            if *props.layer() != Layer::Layer3 {
                return None;
            }
            ("mp3", "mp3", (*props).into())
        }
        FileType::Mp4 => {
            let audio = Mp4File::read_from(&mut reader, opts).ok()?;
            let props = audio.properties();
            let codec = match props.codec()? {
                Mp4Codec::AAC => "aac",
                Mp4Codec::ALAC => "alac",
                Mp4Codec::FLAC => "flac",
                Mp4Codec::MP3 => "mp3",
                _ => return None,
            };
            ("m4a", codec, props.clone().into())
        }
        FileType::Wav => {
            let audio = WavFile::read_from(&mut reader, opts).ok()?;
            let props = audio.properties();
            if !matches!(props.format(), WavFormat::PCM | WavFormat::IEEE_FLOAT) {
                return None;
            }
            ("wav", "pcm", (*props).into())
        }
        other => {
            let (container, codec) = match other {
                FileType::Flac => ("flac", "flac"),
                FileType::Aac => ("aac", "aac"),
                FileType::Opus => ("ogg", "opus"),
                FileType::Vorbis => ("ogg", "vorbis"),
                _ => return None,
            };
            let audio = Probe::with_file_type(reader, other)
                .options(opts)
                .read()
                .ok()?;
            (container, codec, audio.properties().clone())
        }
    };
    measured(container, codec, &properties)
}

fn measured(container: &str, codec: &str, properties: &FileProperties) -> Option<MeasuredAudio> {
    if properties.duration().is_zero() {
        return None;
    }
    MeasuredAudio {
        container: container.into(),
        codec: codec.into(),
        bitrate: properties
            .audio_bitrate()
            .filter(|value| *value > 0)
            .map(|value| i64::from(value) * 1000),
        sample_rate: properties
            .sample_rate()
            .filter(|value| *value > 0)
            .map(i64::from),
        bit_depth: properties
            .bit_depth()
            .filter(|value| (1..=64).contains(value)),
    }
    .validated()
}

mod upgrade;
pub use upgrade::strictly_better;

/// A verified ready asset which an autonomous acquisition must improve on.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct QualityBaseline {
    pub asset_id: String,
    pub digest: String,
    pub quality: MeasuredAudio,
}

impl QualityBaseline {
    pub fn accepts(&self, digest: &str, quality: &MeasuredAudio) -> bool {
        self.digest != digest && strictly_better(&self.quality, quality)
    }
}

#[cfg(test)]
mod tests;
