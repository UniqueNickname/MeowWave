use sqlx::{Connection, SqliteConnection};
use tokio::sync::MutexGuard;

use super::{
    availability::{enqueue, FileState},
    profile_db, AuthClient, Path, PathBuf, Session, Uuid,
};
use crate::audio::AudioError;

pub(crate) mod analysis;
pub(crate) mod artwork;
pub(crate) mod auto_download;
pub(crate) mod directory;
pub(crate) mod layout;
pub(crate) mod linked_inventory;
pub(crate) mod local_file_queue;
pub(crate) mod lyrics;
pub(crate) mod managed;
pub(crate) mod retention;

pub(crate) struct LocalAudioProfile<'a> {
    _session: MutexGuard<'a, Option<Session>>,
    wake: &'a crate::profile_work::wake::Wake,
    pub(crate) path: PathBuf,
    pub(crate) device: Uuid,
    database: SqliteConnection,
    managed_root: Option<PathBuf>,
    legacy_layout: bool,
}

impl<'a> LocalAudioProfile<'a> {
    pub(crate) async fn open(
        state: &'a AuthClient,
        expected: Option<&Path>,
    ) -> Result<Self, AudioError> {
        let current = state.lock_session().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AudioError::AudioProfileUnavailable)?;
        let path = profile_db::profile_path(&state.data_root, &session.origin, session.user.id);
        if expected.is_some_and(|expected| expected != path) {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let mut database = profile_db::open_database(&path)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let (managed_root, legacy_layout) = directory::read_root(&mut database, &path).await?;
        let device = session.device;
        Ok(Self {
            _session: current,
            wake: &state.wake,
            path,
            device,
            database,
            managed_root,
            legacy_layout,
        })
    }

    pub(crate) async fn request_storage_audio(&mut self, ids: &[Uuid]) -> Result<(), AudioError> {
        let mut tx = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        for &id in ids {
            super::storage_audio_sync::explicit(&mut tx, self.device, id)
                .await
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        }
        tx.commit()
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) async fn request_storage_improvement(
        &mut self,
        recording: Uuid,
    ) -> Result<String, AudioError> {
        let op_id =
            super::storage_audio_sync::improve_quality(&mut self.database, self.device, recording)
                .await
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        self.wake.notice(crate::profile_work::wake::Lane::Reports);
        Ok(op_id)
    }

    #[cfg(windows)]
    pub(crate) async fn storage_improvement_conflicted(
        &mut self,
        op_id: &str,
    ) -> Result<bool, AudioError> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE kind='storage_audio'
             AND op_id=? AND state='conflict')",
        )
        .bind(op_id)
        .fetch_one(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }

    fn managed_committed(&self) {
        use crate::profile_work::wake::Lane;
        for lane in [Lane::Analysis, Lane::AudioOffer, Lane::LyricsOffer] {
            self.wake.notice(lane);
        }
    }

    pub(crate) async fn linked(&mut self, recording: Uuid) -> Result<Option<Vec<u16>>, AudioError> {
        let bytes: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT windows_path FROM local_audio_links WHERE recording_id = ?")
                .bind(recording.to_string())
                .fetch_optional(&mut self.database)
                .await
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        Ok(bytes.map(|bytes| {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect()
        }))
    }

    // Only paths already chosen and remembered by this profile are eligible.
    pub(crate) async fn linked_for_storage(
        &mut self,
        recording: Uuid,
    ) -> Result<Vec<Vec<u8>>, AudioError> {
        sqlx::query_scalar(
            "WITH RECURSIVE linked(id) AS (
               SELECT ?1
               UNION SELECT json_extract(r.payload,'$.recording_id') FROM cached_entities r
               JOIN linked l ON r.entity_id=l.id WHERE r.kind='recording_redirect'
               UNION SELECT r.entity_id FROM cached_entities r JOIN linked l
               ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
             )
             SELECT a.windows_path FROM local_audio_links a JOIN linked l ON l.id=a.recording_id
             ORDER BY a.recording_id<>?1,a.recording_id",
        )
        .bind(recording.to_string())
        .fetch_all(&mut self.database)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }

    pub(crate) async fn remember(
        &mut self,
        recording: Uuid,
        path: &[u16],
    ) -> Result<(), AudioError> {
        let bytes: Vec<u8> = path.iter().flat_map(|part| part.to_le_bytes()).collect();
        let mut transaction = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        sqlx::query(
            "INSERT INTO local_audio_links (recording_id, windows_path) VALUES (?, ?)
             ON CONFLICT (recording_id) DO UPDATE SET windows_path = excluded.windows_path",
        )
        .bind(recording.to_string())
        .bind(bytes)
        .execute(&mut *transaction)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        enqueue(
            &mut transaction,
            self.device,
            recording,
            FileState::Available,
        )
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        transaction
            .commit()
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        self.wake
            .notice(crate::profile_work::wake::Lane::AudioOffer);
        Ok(())
    }

    pub(crate) async fn observe(
        &mut self,
        recording: Uuid,
        available: bool,
    ) -> Result<(), AudioError> {
        let state = if available {
            FileState::Available
        } else {
            FileState::Missing
        };
        let mut transaction = self
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        enqueue(&mut transaction, self.device, recording, state)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        transaction
            .commit()
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use std::{os::windows::ffi::OsStrExt, time::SystemTime};

    use sqlx::{sqlite::SqliteConnectOptions, Connection};

    use super::*;
    use crate::auth::{api::server_url, offline, vault, Role, SessionReply, Status, User};

    #[test]
    fn link_survives_restart_and_is_private_to_the_offline_profile() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path();
            let origin = server_url("http://127.0.0.1:1234").unwrap();
            let (owner, device, recording) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let session = |account, issued_at, expires_at| {
                SessionReply {
                    device_id: None,
                    desktop_authorized: None,
                    user: User {
                        id: account,
                        username: "test".into(),
                        role: Role::User,
                        status: Status::Active,
                        version: 1,
                    },
                    access_token: "x".repeat(43),
                    refresh_token: "y".repeat(43),
                    offline_grant: Some(offline::tests::signed_grant(
                        account, device, issued_at, expires_at, 1,
                    )),
                }
                .into_session(origin.clone(), device, None)
                .unwrap()
            };
            let previous_path = profile_db::profile_path(root, &origin, owner);
            std::fs::create_dir_all(previous_path.parent().unwrap()).unwrap();
            let mut previous = SqliteConnection::connect_with(
                &SqliteConnectOptions::new()
                    .filename(&previous_path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
            sqlx::migrate!().run_to(9, &mut previous).await.unwrap();
            sqlx::query("INSERT INTO sync_state VALUES ('library', 'previous', 0, 1, 1)")
                .execute(&mut previous)
                .await
                .unwrap();
            previous.close().await.unwrap();

            vault::save(root, &session(owner, now, now + 60)).unwrap();
            let auth = AuthClient::new(root.to_owned()).unwrap();
            let mut first = LocalAudioProfile::open(&auth, None).await.unwrap();
            assert_eq!(first.linked(recording).await.unwrap(), None);
            let previous_cursor: String = sqlx::query_scalar("SELECT cursor FROM sync_state")
                .fetch_one(&mut first.database)
                .await
                .unwrap();
            assert_eq!(previous_cursor, "previous");
            let file = root.join("пример.wav");
            std::fs::write(&file, b"fixture").unwrap();
            let path: Vec<u16> = file.as_os_str().encode_wide().collect();
            sqlx::query(
                "CREATE TRIGGER reject_report BEFORE INSERT ON outbox
                         BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
            )
            .execute(&mut first.database)
            .await
            .unwrap();
            assert_eq!(
                first.remember(recording, &path).await,
                Err(AudioError::AudioLinkStorageUnavailable)
            );
            assert_eq!(first.linked(recording).await.unwrap(), None);
            sqlx::query("DROP TRIGGER reject_report")
                .execute(&mut first.database)
                .await
                .unwrap();
            first.remember(recording, &path).await.unwrap();
            first.observe(recording, true).await.unwrap();
            first.observe(recording, false).await.unwrap();
            first.observe(recording, false).await.unwrap();
            drop(first);
            drop(auth);

            let restarted = AuthClient::new(root.to_owned()).unwrap();
            let mut reopened = LocalAudioProfile::open(&restarted, Some(&previous_path))
                .await
                .unwrap();
            assert_eq!(
                reopened.linked(recording).await.unwrap(),
                Some(path.clone())
            );
            assert_eq!(reopened.linked(Uuid::new_v4()).await.unwrap(), None);
            let reports: Vec<(String, i64, String)> = sqlx::query_as(
                "SELECT entity_id, base_version, payload FROM outbox WHERE kind = 'availability' ORDER BY local_seq",
            ).fetch_all(&mut reopened.database).await.unwrap();
            assert_eq!(
                reports,
                [
                    (
                        format!("{device}/{recording}"),
                        0,
                        r#"{"state":"available"}"#.into()
                    ),
                    (
                        format!("{device}/{recording}"),
                        0,
                        r#"{"state":"missing"}"#.into()
                    )
                ]
            );
            drop(reopened);

            *restarted.lock_session().await = Some(session(Uuid::new_v4(), now, now + 60));
            assert!(matches!(
                LocalAudioProfile::open(&restarted, Some(&previous_path)).await,
                Err(AudioError::AudioProfileUnavailable)
            ));
            let mut other = LocalAudioProfile::open(&restarted, None).await.unwrap();
            assert_eq!(other.linked(recording).await.unwrap(), None);
            drop(other);
            // ADR-16: an expired grant does not end the local session.
            // The grant remains valid regardless of `exp` elapsed time.
            *restarted.lock_session().await = Some(session(owner, now - 60, now - 1));
            // The expired grant still allows access; the profile opens.
            let mut expired_profile = LocalAudioProfile::open(&restarted, None).await.unwrap();
            assert_eq!(
                expired_profile.linked(recording).await.unwrap(),
                Some(path.clone())
            );
            drop(expired_profile);
            assert_eq!(std::fs::read(&file).unwrap(), b"fixture");

            use crate::music::MusicProvider;
            use meowwave_native_music::audio_provenance::{
                AudioOrigin, AudioProvenance, Delivery, Method,
            };
            let mut profile = LocalAudioProfile::open(&restarted, None).await.unwrap();
            let managed = profile
                .commit_managed(
                    recording,
                    "Managed fixture".into(),
                    &file,
                    1000,
                    &layout::Metadata::default(),
                    managed::CommitOrigin::new(AudioProvenance::new(
                        Delivery::Direct,
                        AudioOrigin::descriptor(
                            MusicProvider::Youtube,
                            "ABCDEFGHIJK",
                            Method::ProviderDownload,
                            None,
                        ),
                    )),
                )
                .await
                .unwrap();
            assert_eq!(managed.size_bytes, 7);
            let original = managed.provenance.clone();
            let stored_origin: AudioProvenance =
                serde_json::from_str(original.as_deref().unwrap()).unwrap();
            assert_eq!(stored_origin.downloaded_via, Delivery::Direct);
            assert_eq!(stored_origin.origin.unwrap().external_key, "ABCDEFGHIJK");
            drop(profile);
            let mut reopened = LocalAudioProfile::open(&restarted, None).await.unwrap();
            let (_, stored) = reopened.verified_managed(recording).await.unwrap().unwrap();
            assert_eq!(std::fs::read(&stored).unwrap(), b"fixture");
            assert!(stored.ends_with(
                std::path::Path::new("Unknown artist")
                    .join("Unknown album")
                    .join("Managed fixture.wav")
            ));
            assert_eq!(
                stored.extension().and_then(|value| value.to_str()),
                Some("wav")
            );
            assert_eq!(reopened.linked(recording).await.unwrap(), Some(path));
            // Re-downloading a deleted file reuses its readable path.
            assert!(reopened
                .managed_list()
                .await
                .unwrap()
                .iter()
                .any(|item| item.recording_id == recording.to_string()));
            std::fs::remove_file(&stored).unwrap();
            assert!(reopened.managed_list().await.unwrap().is_empty());
            reopened
                .commit_managed(
                    recording,
                    "Managed fixture".into(),
                    &file,
                    1000,
                    &layout::Metadata::default(),
                    managed::CommitOrigin::new(AudioProvenance::new(
                        Delivery::Storage,
                        AudioOrigin::descriptor(
                            MusicProvider::Soundcloud,
                            "123",
                            Method::ProviderDownload,
                            None,
                        ),
                    )),
                )
                .await
                .unwrap();
            let (copy, redownloaded) = reopened.verified_managed(recording).await.unwrap().unwrap();
            assert_eq!(copy.provenance, original);
            assert_eq!(redownloaded, stored);
            std::fs::write(&stored, b"damaged").unwrap();
            assert!(reopened
                .verified_managed(recording)
                .await
                .unwrap()
                .is_none());
            assert_eq!(std::fs::read(&file).unwrap(), b"fixture");
            let alternate = file.with_file_name("new-bytes.wav");
            std::fs::write(&alternate, b"other audio").unwrap();
            let replaced = reopened
                .commit_managed(
                    recording,
                    "Managed fixture".into(),
                    &alternate,
                    1000,
                    &layout::Metadata::default(),
                    managed::CommitOrigin::new(AudioProvenance::new(Delivery::LocalImport, None)),
                )
                .await
                .unwrap();
            assert_ne!(replaced.sha256, managed.sha256);
            let new_origin: AudioProvenance =
                serde_json::from_str(replaced.provenance.as_deref().unwrap()).unwrap();
            assert_eq!(new_origin, AudioProvenance::unknown());
            drop(reopened);

            // A broken profile database must not prevent temporary playback
            // or allow audio from a different account to be opened.
            use crate::library::local_profile::{hold_profile_scope, profile_scope};
            let scope = profile_scope(&restarted).await.unwrap();
            std::fs::write(&scope.path, b"not a SQLite database").unwrap();
            assert!(matches!(
                LocalAudioProfile::open(&restarted, None).await,
                Err(AudioError::AudioLinkStorageUnavailable)
            ));
            let lease = hold_profile_scope(&restarted, &scope).await.unwrap();
            assert!(restarted.session_is_locked());
            drop(lease);
            *restarted.lock_session().await = Some(session(Uuid::new_v4(), now, now + 60));
            assert!(hold_profile_scope(&restarted, &scope).await.is_err());
        });
    }
}
