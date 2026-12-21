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

type Pixels = [u8; CHANNELS];

#[derive(Clone)]
pub(in crate::catalog) struct Sample {
    original: Pixels,
    unpadded: Option<Pixels>,
}

impl Sample {
    pub(in crate::catalog) fn matches(&self, other: &Self) -> bool {
        let mut shapes = std::iter::once(&self.original).chain(self.unpadded.iter());
        shapes.any(|left| {
            std::iter::once(&other.original)
                .chain(other.unpadded.iter())
                .any(|right| {
                    let distances = left.iter().zip(right).map(|(a, b)| a.abs_diff(*b));
                    distances.clone().map(usize::from).sum::<usize>() <= 4 * CHANNELS
                        && distances.filter(|&delta| delta > 18).count() <= CHANNELS / 32
                })
        })
    }
}

fn pixels(image: &image::RgbImage) -> Option<Pixels> {
    let pixels: Pixels =
        image::imageops::resize(image, WIDTH, WIDTH, image::imageops::FilterType::Triangle)
            .into_raw()
            .try_into()
            .ok()?;
    let width = WIDTH as usize;
    let mut variation = 0;
    let mut edges = 0;
    let (by_position, _) = pixels.as_chunks::<3>();
    for (index, pixel) in by_position.iter().enumerate() {
        let right = (index % width + 1 < width).then_some(index + 1);
        let down = (index + width < width * width).then_some(index + width);
        for neighbor in [right, down].into_iter().flatten() {
            let delta: usize = pixel
                .iter()
                .zip(&by_position[neighbor])
                .map(|(left, right)| usize::from(left.abs_diff(*right)))
                .sum();
            variation += delta;
            edges += usize::from(delta >= 54);
        }
    }
    // Require both overall texture and localized edges. Flat covers and smooth
    // gradients are not identity evidence, irrespective of their color.
    (variation >= 5 * 3 * 2 * width * (width - 1) && edges >= 8).then_some(pixels)
}

// Some CDNs add thin symmetrical black bands to fit rectangular artwork
// into a square. Ignore only verified bands, not arbitrary artwork crops.
fn dark_bands(length: u32, is_dark: impl Fn(u32) -> bool) -> (u32, u32) {
    let leading = (0..length).take_while(|&index| is_dark(index)).count() as u32;
    let trailing = (0..length)
        .take_while(|&index| is_dark(length - 1 - index))
        .count() as u32;
    if leading >= 2
        && trailing >= 2
        && leading.abs_diff(trailing) <= 2.max(length / 100)
        && leading.max(trailing) <= length / 8
    {
        (leading, trailing)
    } else {
        (0, 0)
    }
}

fn unpadded_pixels(image: &image::RgbImage) -> Option<Pixels> {
    let (w, h) = image.dimensions();
    let near_black = |x, y| image.get_pixel(x, y).0.iter().all(|&channel| channel <= 24);
    let (top, bottom) = dark_bands(h, |y| {
        (0..w).filter(|&x| near_black(x, y)).count() * 100 >= w as usize * 97
    });
    let (left, right) = dark_bands(w, |x| {
        (0..h).filter(|&y| near_black(x, y)).count() * 100 >= h as usize * 97
    });
    if top + bottom + left + right == 0 {
        return None;
    }
    pixels(
        &image::imageops::crop_imm(image, left, top, w - left - right, h - top - bottom).to_image(),
    )
}

fn sample(bytes: &[u8]) -> Option<Sample> {
    // Only the bounded, decoded and re-encoded thumbnail from download_url
    // enters here. Compare low-resolution color, not the CDN's JPEG bytes.
    let image = image::load_from_memory_with_format(bytes, ImageFormat::WebP)
        .ok()?
        .into_rgb8();
    Some(Sample {
        original: pixels(&image)?,
        unpadded: unpadded_pixels(&image),
    })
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
pub(in crate::catalog) fn seed_test_cover(url: &str, image: &image::RgbImage) {
    let original = pixels(image).expect("non-blank fixture");
    CACHE.get_or_init(Default::default).lock().unwrap().insert(
        url.into(),
        (
            Instant::now(),
            Sample {
                original,
                unpadded: None,
            },
        ),
    );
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

    #[test]
    fn accepts_low_contrast_grayscale_art_but_not_flat_or_smooth_placeholders() {
        let art = |size, invert| {
            image::RgbImage::from_fn(size, size, |x, y| {
                let bright = ((x * 3 / size + y * 4 / size) % 2 == 0) != invert;
                let shade = if bright { 95 } else { 40 };
                image::Rgb([shade, shade, shade])
            })
        };
        let first = sample(&encoded(art(128, false)).bytes).unwrap();
        assert!(first.matches(&sample(&encoded(art(256, false)).bytes).unwrap()));
        assert!(!first.matches(&sample(&encoded(art(256, true)).bytes).unwrap()));
        let smooth = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 100])
        });
        assert!(sample(&encoded(smooth).bytes).is_none());
    }

    #[test]
    fn accepts_symmetrical_letterbox_but_not_arbitrary_crop() {
        let art = image::RgbImage::from_fn(160, 144, |x, y| {
            let colors = [[220, 30, 25], [185, 210, 43], [8, 124, 210]];
            image::Rgb(colors[((x / 24) + (y / 24) * 2) as usize % colors.len()])
        });
        let mut framed = image::RgbImage::from_pixel(160, 160, image::Rgb([0, 0, 0]));
        image::imageops::replace(&mut framed, &art, 0, 8);
        let original = sample(&encoded(art.clone()).bytes).unwrap();
        assert!(original.matches(&sample(&encoded(framed).bytes).unwrap()));
        let crop = image::imageops::crop_imm(&art, 0, 0, 160, 126).to_image();
        assert!(!original.matches(&sample(&encoded(crop).bytes).unwrap()));
    }
}
