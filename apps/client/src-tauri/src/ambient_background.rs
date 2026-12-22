//! Device-local custom wallpaper. No server, profile database, or sync dependency.
use std::{
    fs::{self, File},
    io::{Cursor, ErrorKind, Read, Write},
    path::Path,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{codecs::jpeg::JpegEncoder, ImageFormat, ImageReader, Limits};
use tauri::{AppHandle, Manager};

const MAX_INPUT: usize = 12 * 1024 * 1024;
const MAX_SIDE: u32 = 2560;
const FILE: &str = "ambient-background.jpg";
const INVALID: &str = "BACKGROUND_INVALID_IMAGE";
const UNAVAILABLE: &str = "BACKGROUND_STORAGE_UNAVAILABLE";

fn read(root: &Path) -> Result<Option<String>, &'static str> {
    let file = match File::open(root.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNAVAILABLE),
    };
    let mut bytes = Vec::new();
    file.take(MAX_INPUT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() > MAX_INPUT || image::guess_format(&bytes).ok() != Some(ImageFormat::Jpeg) {
        return Err(INVALID);
    }
    Ok(Some(data_url(&bytes)))
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes))
}

fn normalize(encoded: &str) -> Result<Vec<u8>, &'static str> {
    if encoded.len() > MAX_INPUT.div_ceil(3) * 4 {
        return Err(INVALID);
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| INVALID)?;
    if bytes.is_empty() || bytes.len() > MAX_INPUT {
        return Err(INVALID);
    }
    let format = image::guess_format(&bytes).map_err(|_| INVALID)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err(INVALID);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| INVALID)?;
    let image = if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        image.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 85)
        .encode_image(&image.to_rgb8())
        .map_err(|_| INVALID)?;
    if bytes.len() > MAX_INPUT {
        return Err(INVALID);
    }
    Ok(bytes)
}

fn save(root: &Path, encoded: &str) -> Result<String, &'static str> {
    // Validate and normalize before touching an existing image.
    let bytes = normalize(encoded)?;
    fs::create_dir_all(root).map_err(|_| UNAVAILABLE)?;
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|_| UNAVAILABLE)?;
    temp.write_all(&bytes).map_err(|_| UNAVAILABLE)?;
    temp.as_file().sync_all().map_err(|_| UNAVAILABLE)?;
    temp.persist(root.join(FILE)).map_err(|_| UNAVAILABLE)?;
    Ok(data_url(&bytes))
}

fn clear(root: &Path) -> Result<(), &'static str> {
    match fs::remove_file(root.join(FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(UNAVAILABLE),
    }
}

#[tauri::command]
pub(crate) async fn ambient_background_read(app: AppHandle) -> Result<Option<String>, &'static str> {
    let root = app.path().app_data_dir().map_err(|_| UNAVAILABLE)?;
    tauri::async_runtime::spawn_blocking(move || read(&root))
        .await
        .map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub(crate) async fn ambient_background_save(
    app: AppHandle,
    image: String,
) -> Result<String, &'static str> {
    let root = app.path().app_data_dir().map_err(|_| UNAVAILABLE)?;
    tauri::async_runtime::spawn_blocking(move || save(&root, &image))
        .await
        .map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub(crate) async fn ambient_background_clear(app: AppHandle) -> Result<(), &'static str> {
    let root = app.path().app_data_dir().map_err(|_| UNAVAILABLE)?;
    tauri::async_runtime::spawn_blocking(move || clear(&root))
        .await
        .map_err(|_| UNAVAILABLE)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, RgbImage};

    fn png() -> String {
        let bitmap = DynamicImage::ImageRgb8(RgbImage::new(24, 12));
        let mut bytes = Cursor::new(Vec::new());
        bitmap.write_to(&mut bytes, ImageFormat::Png).unwrap();
        STANDARD.encode(bytes.into_inner())
    }

    #[test]
    fn wallpaper_persists_on_device_and_invalid_replacement_keeps_original() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert_eq!(read(root.path()).unwrap(), None);
        let first = save(root.path(), &png()).unwrap();
        assert!(first.starts_with("data:image/jpeg;base64,"));
        assert_eq!(read(root.path()).unwrap(), Some(first.clone()));
        assert_eq!(save(root.path(), "not base64"), Err(INVALID));
        assert_eq!(
            save(root.path(), &STANDARD.encode(b"<svg/>")),
            Err(INVALID)
        );
        assert_eq!(read(root.path()).unwrap(), Some(first));
        assert_eq!(read(other.path()).unwrap(), None);
        clear(root.path()).unwrap();
        clear(root.path()).unwrap();
        assert_eq!(read(root.path()).unwrap(), None);
    }
}
