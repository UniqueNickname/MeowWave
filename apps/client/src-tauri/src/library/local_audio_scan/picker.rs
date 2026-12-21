use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use tauri::{AppHandle, Manager};
use windows::Win32::{
    Foundation::{ERROR_CANCELLED, HWND},
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    },
    UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT,
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS,
        FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    },
};

use super::{Error, Selection};
use meowwave_native_music::local_audio_scan::MAX_SELECTION;

pub(super) async fn choose(
    app: &AppHandle,
    selection: Selection,
) -> Result<Option<Vec<PathBuf>>, Error> {
    let window = app.get_webview_window("main").ok_or(Error::Unavailable)?;
    let owner = window.clone();
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .run_on_main_thread(move || {
            let result = owner
                .hwnd()
                .map_err(|_| Error::Unavailable)
                .and_then(|owner| select(owner, selection));
            let _ = send.send(result);
        })
        .map_err(|_| Error::Unavailable)?;
    receive.await.map_err(|_| Error::Unavailable)?
}

fn select(owner: HWND, selection: Selection) -> Result<Option<Vec<PathBuf>>, Error> {
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    // The Tauri window and its native dialog both live on this STA thread.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            .ok()
            .map_err(|_| Error::Unavailable)?;
        let _com = Com;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .map_err(|_| Error::Unavailable)?;
        let mut options = FOS_ALLOWMULTISELECT
            | FOS_FORCEFILESYSTEM
            | FOS_PATHMUSTEXIST
            | FOS_NODEREFERENCELINKS
            | FOS_NOCHANGEDIR
            | FOS_DONTADDTORECENT;
        options |= match selection {
            Selection::Files => FOS_FILEMUSTEXIST,
            Selection::Folders => FOS_PICKFOLDERS,
        };
        dialog.SetOptions(options).map_err(|_| Error::Unavailable)?;
        if let Err(error) = dialog.Show(Some(owner)) {
            return if error.code() == ERROR_CANCELLED.to_hresult() {
                Ok(None)
            } else {
                Err(Error::Unavailable)
            };
        }
        let items = dialog.GetResults().map_err(|_| Error::Unavailable)?;
        let count = items.GetCount().map_err(|_| Error::Unavailable)? as usize;
        if count > MAX_SELECTION {
            return Err(Error::SelectionLimit);
        }
        let mut paths = Vec::with_capacity(count);
        for index in 0..count {
            let item = items
                .GetItemAt(index as u32)
                .map_err(|_| Error::Unavailable)?;
            let pointer = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|_| Error::Unavailable)?;
            if pointer.is_null() {
                return Err(Error::Unavailable);
            }
            let path = PathBuf::from(OsString::from_wide(pointer.as_wide()));
            CoTaskMemFree(Some(pointer.0.cast()));
            paths.push(path);
        }
        if paths.is_empty() {
            Ok(None)
        } else {
            Ok(Some(paths))
        }
    }
}
