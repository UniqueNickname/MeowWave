use super::*;
use meowwave_native_music::provider_registry::central::SourceId;
use std::{collections::HashMap, sync::OnceLock};
use tokio::sync::Semaphore;

const WIDTH: u32 = 16;
const CHANNELS: usize = (WIDTH * WIDTH * 3) as usize;
const KEEP: Duration = Duration::from_secs(1_800);
const MAX_CACHED: usize = 512;

type Cache = std::sync::Mutex<HashMap<String, (Instant, Sample)>>;
static CACHE: OnceLock<Cache> = OnceLock::new();
static FETCHES: Semaphore = Semaphore::const_new(8);

#[derive(Clone)]
pub(in crate::catalog) struct Sample([u8; CHANNELS]);

impl Sample {
    pub(in crate::catalog) fn matches(&self, other: &Self) -> bool {
        let distances = self.0.iter().zip(&other.0).map(|(a, b)| a.abs_diff(*b));
        distances.clone().map(usize::from).sum::<usize>() <= 4 * CHANNELS
            && distances.filter(|&delta| delta > 18).count() <= CHANNELS / 32
    }
}

fn sample(bytes: &[u8]) -> Option<Sample> {
    // Only the bounded, decoded and re-encoded thumbnail from download_url
    // enters here. Compare low-resolution color, not the CDN's JPEG bytes.
    let image = image::load_from_memory_with_format(bytes, ImageFormat::WebP).ok()?;
    let pixels: [u8; CHANNELS] = image
        .resize_exact(WIDTH, WIDTH, image::imageops::FilterType::Triangle)
        .into_rgb8()
        .into_raw()
        .try_into()
        .ok()?;
    let spatial = pixels
        .iter()
        .zip(pixels.iter().skip(3))
        .map(|(a, b)| usize::from(a.abs_diff(*b)))
        .sum::<usize>();
    (spatial >= 10 * (CHANNELS - 3)).then_some(Sample(pixels))
}

pub(in crate::catalog) async fn read(
    catalog: &Catalog,
    source: SourceId,
    raw: &str,
) -> Option<Sample> {
    let url = match source {
        SourceId::Deezer => trusted_cover_url(raw),
        SourceId::Monochrome => meowwave_native_music::monochrome_artwork::cover_url(raw),
        SourceId::Netease => meowwave_native_music::netease_artwork::cover_url(raw),
        SourceId::Bandcamp => meowwave_native_music::bandcamp_artwork::cover_url(raw),
        _ => None,
    }?;
    if !source_for_url(&url).permitted(&catalog.database).await {
        return None;
    }
    let cache = CACHE.get_or_init(Default::default);
    let key = url.to_string();
    let cached = || {
        let lock = cache.lock().ok()?;
        lock.get(&key)
            .filter(|(at, _)| at.elapsed() < KEEP)
            .map(|(_, sample)| sample.clone())
    };
    if let Some(image) = cached() {
        return Some(image);
    }
    let _slot = FETCHES.acquire().await.ok()?;
    if let Some(image) = cached() {
        return Some(image);
    }
    let image = download_url(catalog, url).await.ok().flatten()?;
    let sample = tokio::task::spawn_blocking(move || sample(&image.bytes))
        .await
        .ok()??;
    if let Ok(mut lock) = cache.lock() {
        lock.retain(|_, (at, _)| at.elapsed() < KEEP);
        if lock.len() < MAX_CACHED {
            lock.insert(key, (Instant::now(), sample.clone()));
        }
    }
    Some(sample)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(image: image::RgbImage) -> Image {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        thumbnail(bytes.into_inner()).unwrap()
    }

    #[test]
    fn accepts_same_art_at_two_sizes_but_not_other_art_or_a_blank_cover() {
        let grid = |size, invert| {
            image::RgbImage::from_fn(size, size, |x, y| {
                let v = if ((x * 4 / size + y * 4 / size) % 2 == 0) == invert {
                    0
                } else {
                    255
                };
                image::Rgb([v, v, v])
            })
        };
        let first = sample(&encoded(grid(128, false)).bytes).unwrap();
        assert!(first.matches(&sample(&encoded(grid(256, false)).bytes).unwrap()));
        assert!(!first.matches(&sample(&encoded(grid(256, true)).bytes).unwrap()));
        assert!(sample(
            &encoded(image::RgbImage::from_pixel(32, 32, image::Rgb([135, 0, 0]))).bytes
        )
        .is_none());
    }
}
