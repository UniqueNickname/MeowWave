use serde::Serialize;
#[cfg(not(target_os = "android"))]
use tauri::Manager;

#[cfg(not(target_os = "android"))]
mod ambient_background;
#[cfg(not(target_os = "android"))]
mod audio;
#[cfg(not(target_os = "android"))]
mod auth;
#[cfg(not(target_os = "android"))]
mod background;
#[cfg(not(target_os = "android"))]
mod background_artwork;
#[cfg(not(target_os = "android"))]
mod downloads;
#[cfg(not(target_os = "android"))]
mod library;
#[cfg(not(target_os = "android"))]
mod lyrics;
#[cfg(not(target_os = "android"))]
mod music;
#[cfg(not(target_os = "android"))]
mod profile_work;

#[derive(Serialize)]
struct RuntimeCapabilities {
    playback: bool,
    media_session: bool,
    managed_storage: bool,
    storage_access_framework: bool,
    secure_credentials: bool,
    notifications: bool,
    downloads: bool,
    background_tasks: bool,
    background_playback: bool,
}

#[derive(Serialize)]
struct RuntimeInfo {
    platform: &'static str,
    architecture: &'static str,
    version: &'static str,
    capabilities: RuntimeCapabilities,
}

#[tauri::command]
fn native_runtime() -> RuntimeInfo {
    RuntimeInfo {
        platform: std::env::consts::OS,
        architecture: std::env::consts::ARCH,
        version: env!("CARGO_PKG_VERSION"),
        capabilities: RuntimeCapabilities {
            playback: cfg!(windows),
            media_session: cfg!(windows),
            managed_storage: cfg!(windows),
            storage_access_framework: false,
            secure_credentials: cfg!(windows),
            notifications: false,
            downloads: cfg!(windows),
            background_tasks: false,
            background_playback: false,
        },
    }
}

/// Pending Turnstile token for the Monochrome challenge overlay; `None` means
/// the overlay failed before delivering a token.
static CHALLENGE_PENDING: std::sync::Mutex<Option<std::sync::mpsc::Sender<Option<String>>>> =
    std::sync::Mutex::new(None);

/// Shows the Monochrome challenge page in an overlay inside the main window;
/// the sitekey is bound to monochrome.st, so the widget renders in an iframe
/// and the solved token arrives via postMessage.
const CHALLENGE_SCRIPT: &str = r#"
(() => {
  const OVERLAY_ID = 'meowwave-turnstile-overlay';
  const onMessage = (event) => {
    const data = event.data;
    if (!data || data.type !== 'monochrome-challenge') return;
    if (data.state !== 'done' && data.state !== 'error') return;
    window.removeEventListener('message', onMessage);
    document.getElementById(OVERLAY_ID)?.remove();
    window.__TAURI_INTERNALS__.invoke('monochrome_challenge_done', { token: data.token ?? null });
  };
  if (document.getElementById(OVERLAY_ID)) return;
  window.addEventListener('message', onMessage);
  const overlay = document.createElement('div');
  overlay.id = OVERLAY_ID;
  overlay.style.cssText = 'position:fixed;inset:0;z-index:2147483000;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.5);';
  const panel = document.createElement('div');
  panel.style.cssText = 'display:flex;flex-direction:column;align-items:center;gap:var(--space-md,1rem);padding:var(--space-lg,1.5rem);background:var(--color-elevated,#16161c);color:var(--color-text-primary,#fff);border:var(--border-width,1px) solid var(--color-border,#3a3a44);border-radius:var(--radius-panel,1rem);';
  const title = document.createElement('div');
  title.textContent = 'Monochrome';
  title.style.cssText = 'font-size:.875rem;font-weight:600;';
  const frame = document.createElement('iframe');
  frame.src = 'https://monochrome.st/challenge';
  frame.style.cssText = 'width:304px;height:74px;border:0;';
  panel.append(title, frame);
  overlay.appendChild(panel);
  document.body.appendChild(overlay);
})();
"#;

#[cfg(windows)]
fn challenge_token(app: &tauri::AppHandle) -> Result<String, meowwave_native_music::MusicError> {
    let (sender, receiver) = std::sync::mpsc::channel();
    *CHALLENGE_PENDING
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(sender);
    let window_app = app.clone();
    app.run_on_main_thread(move || {
        let Some(window) = window_app.get_webview_window("main") else {
            return;
        };
        let _ = window.eval(CHALLENGE_SCRIPT);
    })
    .map_err(|_| meowwave_native_music::MusicError::ProviderFailed)?;
    let token = receiver
        .recv()
        .map_err(|_| meowwave_native_music::MusicError::ProviderFailed)?
        .ok_or(meowwave_native_music::MusicError::ProviderAuthenticationRequired)?;
    share_session(app, &token);
    Ok(token)
}

/// Exchanges the one-time Turnstile token once, caches the resulting session
/// for local playback and shares it with Storage through Server. The adapter
/// then reuses the shared session instead of spending the token again.
#[cfg(windows)]
fn share_session(app: &tauri::AppHandle, token: &str) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return,
    };
    let Ok((session, expires_at)) =
        runtime.block_on(meowwave_native_music::exchange_challenge(token))
    else {
        return;
    };
    meowwave_native_music::set_session(Some((session.clone(), expires_at)));
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let auth = handle.state::<auth::AuthClient>();
        let mut current = auth.lock_session().await;
        let Some(account) = current.as_mut() else {
            return;
        };
        let _: Result<serde_json::Value, _> = account
            .request_json(&auth, "v1/storage/monochrome-session", 1024, |url| {
                auth.http.post(url).json(&serde_json::json!({
                    "session": session,
                    "expires_at": expires_at,
                }))
            })
            .await;
    });
}

#[tauri::command]
fn monochrome_challenge_done(token: Option<String>) {
    let pending = CHALLENGE_PENDING
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    if let Some(sender) = pending {
        let _ = sender.send(token);
    }
}

#[cfg(not(target_os = "android"))]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    #[cfg(windows)]
    let builder = builder.on_window_event(|window, event| {
        if matches!(event, tauri::WindowEvent::Focused(false)) {
            let app = window.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Some(audio) = app.try_state::<audio::AudioService>() {
                    audio.checkpoint().await;
                }
            });
        }
    });
    builder
        .setup(|app| {
            let data_root = app.path().app_data_dir()?;
            if meowwave_native_music::search_trace::enabled() {
                eprintln!(
                    "meowwave: audio search diagnostics enabled; logs: {}",
                    data_root
                        .join("profiles")
                        .join("<profile>")
                        .join("audio-search-logs")
                        .display()
                );
            } else {
                eprintln!("meowwave: audio search diagnostics disabled");
            }
            app.manage(auth::AuthClient::new(data_root.clone())?);
            app.manage(lyrics::service::LyricsService::new()?);
            app.manage(music::DiscoveryService::default());
            app.manage(library::catalog::artwork::discovery::DiscoveryArtwork::new()?);
            app.manage(downloads::DownloadService::default());
            app.manage(library::local_audio_scan::Service::default());
            #[cfg(windows)]
            {
                app.manage(audio::AudioService::new()?);
                let handle = app.handle().clone();
                meowwave_native_music::set_challenge(move || challenge_token(&handle));
            }
            app.manage(background::Background::start(app.handle(), data_root));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            native_runtime,
            monochrome_challenge_done,
            ambient_background::ambient_background_read,
            ambient_background::ambient_background_save,
            ambient_background::ambient_background_clear,
            background_artwork::ambient_background_variant,
            background_artwork::queue::ambient_background_queue,
            library::local_audio_scan::local_audio_scan,
            auth::auth_connect,
            auth::auth_profile,
            auth::username::auth_change_username,
            auth::auth_logout,
            auth::devices::auth_devices,
            auth::devices::auth_revoke_device,
            auth::pairing::auth_pairing_create,
            auth::pairing::auth_pairing_status,
            auth::pairing::auth_pairing_approve,
            auth::pairing::auth_pairing_cancel,
            library::recommendation_admin::recommendation_admin_read,
            library::recommendation_admin::recommendation_admin_save,
            library::ai_admin::ai_admin_read,
            library::ai_admin::ai_admin_save,
            library::ai_admin::ai_admin_check,
            library::source_policy_admin::source_policy_admin_read,
            library::source_policy_admin::source_policy_admin_write,
            library::recommendation_admin::recommendation_admin_jobs,
            library::storage_admin::storage_admin_overview,
            library::storage_admin::storage_admin_source_statistics,
            library::storage_admin::storage_admin_policy,
            library::storage_admin::storage_admin_batch,
            library::storage_admin::storage_admin_cancel,
            library::storage_admin::storage_admin_retry,
            library::storage_admin::storage_admin_cancel_job,
            library::storage_admin::storage_admin_clear_history,
            library::storage_admin::storage_admin_pairing,
            library::storage_admin::storage_admin_revoke,
            library::storage_admin::storage_admin_forget,
            library::storage_admin::storage_admin_update_node,
            library::storage_admin::storage_admin_delete_object,
            library::catalog::catalog_page,
            library::catalog::projection::catalog_metadata,
            library::catalog::external::discovery_state::discovery_track_states,
            library::catalog::external::discovery_state::queue_discovery_like,
            library::recommendations::recommendations,
            library::recommendations::recommendation_cached,
            library::catalog::metadata::catalog_discovery,
            auth::collection_reads::collection_cancel_read,
            library::catalog::metadata::metadata_search,
            library::catalog::metadata::import_metadata_lookup,
            library::catalog::metadata::metadata_import_release,
            library::catalog::metadata::discovery_import_recording,
            library::catalog::followed_artists::followed_artists,
            library::catalog::followed_artists::followed_artist_state,
            library::catalog::followed_artists::set_followed_artist,
            library::catalog::discovery_albums::discovery_album_state,
            library::catalog::discovery_albums::set_discovery_album,
            library::catalog::saved_albums::saved_album_state,
            library::catalog::saved_albums::set_saved_album,
            library::catalog::artwork::catalog_artwork,
            library::catalog::album_admin::catalog_album_admin,
            library::catalog::release_equivalences::catalog_release_equivalence,
            library::catalog::release_visibility::artist_release_visibility,
            library::catalog::recording_admin::catalog_recording_admin,
            library::catalog::artist_admin::catalog_artist_admin,
            library::catalog::artist_admin::catalog_artist_profile,
            library::catalog::artwork::manual::catalog_artwork_admin_read,
            library::catalog::artwork::manual::catalog_artwork_admin_write,
            library::catalog::artwork::manual::catalog_artwork_admin_preview,
            library::catalog::artwork::manual::catalog_artwork_admin_upload,
            library::catalog::artwork::manual::catalog_artwork_override,
            library::catalog::artwork::manual::catalog_artwork_target,
            library::catalog::artwork::discovery::discovery_artwork,
            library::collection_files::collection_file_pick,
            library::yandex::yandex_music,
            library::import_collections::import_preview,
            library::import_collections::import_yandex_analyze,
            library::import_collections::import_confirm,
            library::import_collections::import_jobs,
            library::likes::set_liked,
            library::likes::like_conflicts,
            library::likes::resolve_like,
            library::playlists::playlist_page,
            library::playlists::playlist_create,
            library::playlists::playlist_rename,
            library::playlists::playlist_delete,
            library::playlists::playlist_items,
            library::playlists::playlist_insert,
            library::playlists::playlist_remove,
            library::playlists::playlist_move,
            library::sync_snapshot::sync_snapshot,
            library::playlists::outbox::playlist_removal_conflicts,
            library::playlists::outbox::resolve_playlist_removal,
            library::playlists::outbox::playlist_creation_conflicts,
            library::playlists::outbox::resolve_playlist_creation,
            library::playlists::outbox::playlist_rename_conflicts,
            library::playlists::outbox::resolve_playlist_rename,
            library::catalog::external::publish_external_recording,
            downloads::request_external_action,
            downloads::request_external_playlist,
            library::catalog::external::lookup_music_sources,
            library::catalog::external::player_recording,
            music::search_music,
            music::source_settings::music_source_settings,
            music::source_settings::music_source_statistics,
            music::source_settings::set_music_source_settings,
            music::source_settings::probe_music_source_settings,
            music::check_music_source,
            music::report_music_resolution,
            music::search_trace::music_search_trace,
            music::source_hints::discovery_source_hint,
            music::source_hints::match_discovery_candidates,
            music::source_hints::remember_discovery_source,
            downloads::download_start,
            downloads::storage_request::request_storage_downloads,
            downloads::local_file::download_import_file,
            downloads::local_file::review::download_review_candidates,
            downloads::local_file::review::download_review_open,
            downloads::local_file::review::download_review_decide,
            music::source_hints::remember_duration_candidates,
            downloads::auto_download_policy,
            downloads::set_auto_download_policy,
            downloads::set_download_directory,
            downloads::download_status,
            downloads::embedding_analysis_status,
            downloads::set_embedding_parallelism,
            downloads::download_cancel,
            downloads::download_list,
            downloads::download_inventory_revision,
            downloads::download_inventory_snapshot,
            downloads::download_remove,
            downloads::download_queue,
            downloads::download_retry,
            downloads::download_discard,
            downloads::playlist_download_enabled,
            downloads::set_playlist_download_enabled,
            audio::audio_open_catalog_source,
            audio::audio_prefetch_catalog_source,
            audio::audio_open_managed,
            audio::audio_open_external,
            audio::audio_open,
            audio::audio_control,
            lyrics::backfill::lyrics_backfill_plan,
            lyrics::commands::lyrics_resolve,
            lyrics::commands::lyrics_offline_cache,
            lyrics::library::lyrics_library_status,
            lyrics::library::lyrics_retry_missing,
            lyrics::library::lyrics_mark_missing,
        ])
        .build(tauri::generate_context!())
        .expect("failed to start MeowWave")
        .run(|app, event| {
            let Some(background) = app.try_state::<background::Background>() else {
                return;
            };
            match event {
                tauri::RunEvent::ExitRequested { code, api, .. } if !background.exiting() => {
                    api.prevent_exit();
                    background.request_exit(app.clone(), code.unwrap_or(0));
                }
                tauri::RunEvent::Exit => background.stop(),
                _ => {}
            }
        });
}

// Android starts with a deliberately narrow native boundary. Later mobile stages
// add only implemented commands; desktop source search/admin/analysis workers are
// not compiled or initialized in this target.
#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod android_account;
#[cfg(any(target_os = "android", test))]
mod android_account_core;
#[cfg(target_os = "android")]
mod android_downloads;
#[cfg(target_os = "android")]
mod android_playback;
#[cfg(any(target_os = "android", test))]
mod android_storage;
pub(crate) mod offline_access;

#[cfg(target_os = "android")]
#[tauri::mobile_entry_point]
pub fn run() {
    android::run();
}

#[cfg(test)]
mod permissions_tests;

#[cfg(test)]
mod runtime_contract_tests {
    use super::*;

    #[test]
    fn native_runtime_matches_the_frontend_fixture_without_platform_specific_values() {
        let current = native_runtime();
        let supported = current.capabilities;
        assert_eq!(supported.playback, cfg!(windows));
        assert_eq!(supported.media_session, cfg!(windows));
        assert_eq!(supported.managed_storage, cfg!(windows));
        assert_eq!(supported.secure_credentials, cfg!(windows));
        assert_eq!(supported.downloads, cfg!(windows));

        let mut actual = serde_json::to_value(native_runtime()).unwrap();
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/support/native-runtime.json")).unwrap();
        for key in ["platform", "architecture", "version"] {
            assert!(actual[key].is_string());
            actual[key] = fixture[key].clone();
        }
        for key in [
            "playback",
            "media_session",
            "managed_storage",
            "secure_credentials",
            "downloads",
        ] {
            assert!(actual["capabilities"][key].is_boolean());
            actual["capabilities"][key] = serde_json::Value::Bool(false);
        }
        assert_eq!(actual, fixture);
    }
}
