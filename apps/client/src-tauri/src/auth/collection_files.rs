use std::path::Path;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use tauri::AppHandle;
use tokio::sync::oneshot;

use super::AuthError;

pub(crate) const MAX_COLLECTION_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Serialize)]
pub(crate) struct PickedCollectionFile {
    file_name: String,
    contents_base64: String,
}

fn read_capped(path: &Path) -> Result<PickedCollectionFile, AuthError> {
    let size = std::fs::metadata(path)
        .map_err(|_| AuthError::CollectionDialogUnavailable)?
        .len();
    if size > MAX_COLLECTION_BYTES {
        return Err(AuthError::CollectionFileTooLarge);
    }
    let bytes = std::fs::read(path).map_err(|_| AuthError::CollectionDialogUnavailable)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("collection")
        .to_owned();
    Ok(PickedCollectionFile {
        file_name,
        contents_base64: STANDARD.encode(bytes),
    })
}

#[tauri::command]
pub(crate) async fn collection_file_pick(
    app: AppHandle,
) -> Result<Option<PickedCollectionFile>, AuthError> {
    pick_and_read(&app).await
}

#[cfg(windows)]
async fn pick_and_read(app: &AppHandle) -> Result<Option<PickedCollectionFile>, AuthError> {
    use tauri::{Manager, WebviewWindow};

    let window: WebviewWindow = app
        .get_webview_window("main")
        .ok_or(AuthError::CollectionDialogUnavailable)?;
    let (reply, result) = oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let chosen = owner
                .hwnd()
                .map_err(|_| AuthError::CollectionDialogUnavailable)
                .and_then(|owner| {
                    pick_file(
                        owner,
                        "Audio collections\0*.m3u;*.m3u8;*.csv;*.json;*.txt\0All files\0*.*\0\0",
                    )
                })
                .map(|picked| picked.map(|path| read_capped(Path::new(&path))));
            let _ = reply.send(chosen);
        })
        .map_err(|_| AuthError::CollectionDialogUnavailable)?;
    let picked = result
        .await
        .map_err(|_| AuthError::CollectionDialogUnavailable)??;
    match picked {
        Some(Ok(file)) => Ok(Some(file)),
        Some(Err(error)) => Err(error),
        None => Ok(None),
    }
}

#[cfg(windows)]
pub(crate) fn pick_file(
    owner: windows::Win32::Foundation::HWND,
    filter: &str,
) -> Result<Option<std::path::PathBuf>, AuthError> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::{
        core::{PCWSTR, PWSTR},
        Win32::UI::Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
            OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
    };
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let mut buffer = vec![0_u16; 32_768];
    let mut request = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // Both UTF-16 buffers remain live for the complete synchronous dialog call.
    if !unsafe { GetOpenFileNameW(&mut request) }.as_bool() {
        return if unsafe { CommDlgExtendedError() }.0 == 0 {
            Ok(None)
        } else {
            Err(AuthError::CollectionDialogUnavailable)
        };
    }
    let end = buffer
        .iter()
        .position(|&part| part == 0)
        .ok_or(AuthError::CollectionDialogUnavailable)?;
    buffer.truncate(end);
    Ok(Some(OsString::from_wide(&buffer).into()))
}

#[cfg(not(windows))]
async fn pick_and_read(_: &AppHandle) -> Result<Option<PickedCollectionFile>, AuthError> {
    Err(AuthError::CollectionDialogUnavailable)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn read_capped_accepts_small_files_and_reports_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("mix.m3u8");
        let mut file = std::fs::File::create(&path).expect("file");
        file.write_all(b"#EXTM3U\nSong - Artist\n").expect("write");
        drop(file);
        let picked = read_capped(&path).expect("picked");
        assert_eq!(picked.file_name, "mix.m3u8");
        assert!(!picked.contents_base64.is_empty());
    }

    #[test]
    fn read_capped_rejects_oversized_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("huge.csv");
        let file = std::fs::File::create(&path).expect("file");
        file.set_len(MAX_COLLECTION_BYTES + 1).expect("sparse");
        assert_eq!(
            read_capped(&path).err(),
            Some(AuthError::CollectionFileTooLarge)
        );
    }
}
