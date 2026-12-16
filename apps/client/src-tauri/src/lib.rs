use serde::Serialize;
use tauri::Manager;

mod audio;
mod auth;
mod downloads;
mod library;
mod lyrics;
mod music;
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
            library::catalog::artwork::files::start_maintenance(data_root);
            app.manage(lyrics::service::LyricsService::new()?);
            app.manage(music::DiscoveryService::default());
            app.manage(library::catalog::artwork::discovery::DiscoveryArtwork::new()?);
            app.manage(downloads::DownloadService::default());
            #[cfg(windows)]
            {
                app.manage(audio::AudioService::new()?);
                library::local_audio::analysis::start(app.handle().clone());
                let observer = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let mut interval = tokio::time::interval(std::time::Duration::from_secs(3));
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        interval.tick().await;
                        let auth = observer.state::<auth::AuthClient>();
                        let _ = library::catalog::verified_sources::flush(&auth).await;
                        let _ = library::catalog::observations::flush_one(&auth).await;
                    }
                });
                let uploader = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let mut cursor = library::storage_fallback::Cursor::default();
                    loop {
                        let auth = uploader.state::<auth::AuthClient>();
                        let uploaded = library::storage_fallback::step(&auth, &mut cursor).await;
                        let delay = if uploaded.is_some() { 2 } else { 10 };
                        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                    }
                });
                let lyric_uploader = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let mut cursor = library::lyrics_storage::upload::Cursor::default();
                    loop {
                        let auth = lyric_uploader.state::<auth::AuthClient>();
                        let advanced =
                            library::lyrics_storage::upload::step(&auth, &mut cursor).await;
                        let delay = if advanced.is_some() { 2 } else { 10 };
                        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                    }
                });
                let downloader = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let mut interval = tokio::time::interval(std::time::Duration::from_secs(3));
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        interval.tick().await;
                        let auth = downloader.state::<auth::AuthClient>();
                        let downloads = downloader.state::<downloads::DownloadService>();
                        let _ = downloads.reconcile_likes(&auth).await;
                    }
                });
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let mut interval = tokio::time::interval(std::time::Duration::from_secs(900));
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        interval.tick().await;
                        let audio = handle.state::<audio::AudioService>();
                        let auth = handle.state::<auth::AuthClient>();
                        let downloads = handle.state::<downloads::DownloadService>();
                        if let Some(_lease) = downloads.maintenance_guard() {
                            let _ = audio.maintain(&auth).await;
                        };
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            native_runtime,
            auth::auth_connect,
            auth::auth_profile,
            auth::auth_logout,
            auth::devices::auth_devices,
            auth::devices::auth_revoke_device,
            library::storage_admin::storage_admin_overview,
            library::storage_admin::storage_admin_policy,
            library::storage_admin::storage_admin_batch,
            library::storage_admin::storage_admin_cancel,
            library::storage_admin::storage_admin_retry,
            library::storage_admin::storage_admin_cancel_job,
            library::storage_admin::storage_admin_clear_history,
            library::storage_admin::storage_admin_pairing,
            library::storage_admin::storage_admin_revoke,
            library::storage_admin::storage_admin_forget,
            library::storage_admin::storage_admin_delete_object,
            library::catalog::catalog_page,
            library::catalog::projection::catalog_metadata,
            library::recommendations::recommendations,
            library::recommendations::recommendation_cached,
            library::catalog::metadata::catalog_discovery,
            library::catalog::metadata::metadata_search,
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
            library::catalog::artwork::discovery::discovery_artwork,
            library::collection_files::collection_file_pick,
            library::yandex::yandex_music,
            library::import_collections::import_preview,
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
            music::check_music_source,
            music::report_music_resolution,
            music::search_trace::music_search_trace,
            music::source_hints::discovery_source_hint,
            music::source_hints::match_discovery_candidates,
            music::source_hints::remember_discovery_source,
            downloads::download_start,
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
        .run(tauri::generate_context!())
        .expect("failed to start MeowWave");
}

#[cfg(test)]
mod permissions_tests;
