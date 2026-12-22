use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use meowwave_native_music::local_audio_scan::{scan_with_paths, Issue, ScanEnd, ScanRow};
use tauri::AppHandle;
use uuid::Uuid;

use super::{picker, review, AuthClient, Error, Request, Response, Service};
use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};

const PAGE: usize = 50;
const MAX_ROW_BYTES: usize = 128 * 1024;
const MAX_SPOOL_BYTES: u64 = 128 * 1024 * 1024;

struct PrivateSource {
    path: Vec<u8>,
    root: Vec<u8>,
}

fn path_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

struct Spool {
    file: File,
    rows: Vec<(u64, usize)>,
    sources: Vec<Option<PrivateSource>>,
    source_bytes: u64,
    end: Option<ScanEnd>,
    limit_hit: bool,
    flags: Vec<review::RowFlag>,
    review: review::Draft,
}

impl Spool {
    fn new() -> Result<Self, Error> {
        Ok(Self {
            file: tempfile::tempfile().map_err(|_| Error::Unavailable)?,
            rows: Vec::new(),
            sources: Vec::new(),
            source_bytes: 0,
            end: None,
            limit_hit: false,
            flags: Vec::new(),
            review: review::Draft::default(),
        })
    }

    fn write(&mut self, path: &Path, root: Option<&Path>, row: ScanRow) -> Result<(), Error> {
        let flag = if row.file.is_none()
            || row
                .tags
                .as_ref()
                .and_then(|tags| tags.duration_ms)
                .unwrap_or(0)
                == 0
        {
            review::RowFlag::Error
        } else if row.issues.contains(&Issue::Duplicate) {
            review::RowFlag::Duplicate
        } else {
            review::RowFlag::Ready
        };
        let source = root
            .filter(|_| flag == review::RowFlag::Ready)
            .map(|root| PrivateSource {
                path: path_bytes(path),
                root: path_bytes(root),
            });
        self.source_bytes += source
            .as_ref()
            .map_or(0, |s| (s.path.len() + s.root.len()) as u64);
        let row = serde_json::to_vec(&row).map_err(|_| Error::Unavailable)?;
        if row.len() > MAX_ROW_BYTES {
            return Err(Error::Unavailable);
        }
        let offset = self
            .file
            .seek(SeekFrom::End(0))
            .map_err(|_| Error::Unavailable)?;
        if offset
            .saturating_add(row.len() as u64)
            .saturating_add(self.source_bytes)
            > MAX_SPOOL_BYTES
        {
            self.limit_hit = true;
            return Err(Error::Unavailable);
        }
        self.file.write_all(&row).map_err(|_| Error::Unavailable)?;
        self.rows.push((offset, row.len()));
        self.flags.push(flag);
        self.sources.push(source);
        Ok(())
    }

    fn page(&mut self, offset: usize) -> Result<Response, Error> {
        let total = self.rows.len();
        let offset = offset.min(total);
        let items = self.read_rows(offset..total.min(offset + PAGE))?;
        Ok(Response::Page {
            items,
            offset,
            total,
            end: self.end,
        })
    }
    fn read_rows(
        &mut self,
        indices: impl IntoIterator<Item = usize>,
    ) -> Result<Vec<serde_json::Value>, Error> {
        indices
            .into_iter()
            .map(|index| {
                let &(position, length) = self.rows.get(index).ok_or(Error::Invalid)?;
                let mut row = vec![0; length];
                self.file
                    .seek(SeekFrom::Start(position))
                    .map_err(|_| Error::Unavailable)?;
                self.file
                    .read_exact(&mut row)
                    .map_err(|_| Error::Unavailable)?;
                serde_json::from_slice(&row).map_err(|_| Error::Unavailable)
            })
            .collect()
    }

    fn frozen_sources(&mut self, revision: u32) -> Result<Vec<super::queue::Seed>, Error> {
        self.review
            .frozen(revision)?
            .into_iter()
            .map(|confirmed| {
                let row = self
                    .read_rows([confirmed.index])?
                    .pop()
                    .ok_or(Error::Invalid)?;
                let source = self
                    .sources
                    .get(confirmed.index)
                    .and_then(Option::as_ref)
                    .ok_or(Error::Invalid)?;
                let fingerprint = row.get("file").ok_or(Error::Invalid)?;
                let hex = fingerprint
                    .get("sha256")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| value.len() == 64 && value.is_ascii())
                    .ok_or(Error::Invalid)?;
                let digest = (0..64)
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| Error::Invalid))
                    .collect::<Result<Vec<_>, _>>()?;
                let origin = confirmed
                    .declared_origin
                    .as_deref()
                    .map(review::declared_origin)
                    .transpose()?
                    .flatten();
                Ok(super::queue::Seed {
                    ordinal: i64::try_from(confirmed.index).map_err(|_| Error::Invalid)?,
                    recording_id: confirmed.recording_id,
                    path: source.path.clone(),
                    root: source.root.clone(),
                    size: fingerprint
                        .get("bytes")
                        .and_then(serde_json::Value::as_i64)
                        .ok_or(Error::Invalid)?,
                    digest,
                    duration: row
                        .pointer("/tags/duration_ms")
                        .and_then(serde_json::Value::as_i64)
                        .ok_or(Error::Invalid)?,
                    origin,
                })
            })
            .collect()
    }

    fn review(&self) -> Response {
        Response::Review {
            rows: self.flags.clone(),
            draft: self.review.clone(),
        }
    }
}

pub(super) struct Job {
    id: Uuid,
    scope: ProfileScope,
    canceled: AtomicBool,
    spool: Mutex<Spool>,
}

struct PickerLease<'a>(&'a AtomicBool);
impl Drop for PickerLease<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Service {
    fn job(&self, id: Uuid, scope: &ProfileScope) -> Result<Arc<Job>, Error> {
        let mut current = self.current.lock().map_err(|_| Error::Unavailable)?;
        if current.as_ref().is_some_and(|job| job.scope != *scope) {
            if let Some(job) = current.take() {
                job.canceled.store(true, Ordering::Release);
            }
        }
        current
            .as_ref()
            .filter(|job| job.id == id)
            .cloned()
            .ok_or(Error::Missing)
    }

    pub(super) async fn run(
        &self,
        app: &AppHandle,
        auth: &AuthClient,
        request: Request,
    ) -> Result<Response, Error> {
        let scope = profile_scope(auth).await.map_err(|_| Error::Unavailable)?;
        match request {
            Request::Pick { selection } => {
                if self.picking.swap(true, Ordering::AcqRel) {
                    return Err(Error::Busy);
                }
                let _picker = PickerLease(&self.picking);
                let Some(paths) = picker::choose(app, selection).await? else {
                    return Ok(Response::Cancelled);
                };
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Unavailable)?;
                let job = Arc::new(Job {
                    id: Uuid::new_v4(),
                    scope,
                    canceled: AtomicBool::new(false),
                    spool: Mutex::new(Spool::new()?),
                });
                {
                    let mut current = self.current.lock().map_err(|_| Error::Unavailable)?;
                    if let Some(old) = current.as_ref() {
                        if old.scope == job.scope
                            && old
                                .spool
                                .lock()
                                .map_err(|_| Error::Unavailable)?
                                .end
                                .is_none()
                        {
                            return Err(Error::Busy);
                        }
                        old.canceled.store(true, Ordering::Release);
                    }
                    *current = Some(Arc::clone(&job));
                }
                let id = job.id;
                tauri::async_runtime::spawn_blocking(move || {
                    let end = scan_with_paths(
                        &paths,
                        || job.canceled.load(Ordering::Acquire),
                        |path, root, row| {
                            job.spool
                                .lock()
                                .ok()
                                .is_some_and(|mut spool| spool.write(path, root, row).is_ok())
                        },
                    );
                    if let Ok(mut spool) = job.spool.lock() {
                        spool.end = Some(if spool.limit_hit {
                            ScanEnd::LimitReached
                        } else {
                            end
                        });
                    }
                });
                Ok(Response::Started { id })
            }
            Request::Page { id, offset } => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                self.job(id, &scope)?
                    .spool
                    .lock()
                    .map_err(|_| Error::Unavailable)?
                    .page(offset)
            }
            Request::Evidence { id, offset } => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                let job = self.job(id, &scope)?;
                let page = job
                    .spool
                    .lock()
                    .map_err(|_| Error::Unavailable)?
                    .page(offset)?;
                let Response::Page {
                    items,
                    offset,
                    end: Some(_),
                    ..
                } = page
                else {
                    return Err(Error::Busy);
                };
                let mut db = crate::library::profile_db::open_database(&scope.path)
                    .await
                    .map_err(|_| Error::Unavailable)?;
                let items = super::evidence::assets(&mut db, offset, &items).await?;
                Ok(Response::Evidence { items })
            }
            Request::Resume => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                let current = self.current.lock().map_err(|_| Error::Unavailable)?;
                Ok(current
                    .as_ref()
                    .filter(|job| job.scope == scope)
                    .map_or(Response::Cancelled, |job| Response::Started { id: job.id }))
            }
            Request::Review { id }
            | Request::ReviewRows { id, .. }
            | Request::ReviewEdit { id, .. } => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                let job = self.job(id, &scope)?;
                let mut spool = job.spool.lock().map_err(|_| Error::Unavailable)?;
                if spool.end.is_none() {
                    return Err(Error::Busy);
                }
                match request {
                    Request::ReviewEdit { revision, edit, .. } => {
                        let Spool { flags, review, .. } = &mut *spool;
                        review.apply(flags, revision, edit)?;
                        Ok(spool.review())
                    }
                    Request::ReviewRows { indices, .. } if indices.len() <= PAGE => {
                        Ok(Response::ReviewRows {
                            items: spool.read_rows(indices)?,
                        })
                    }
                    Request::ReviewRows { .. } => Err(Error::Invalid),
                    _ => Ok(spool.review()),
                }
            }
            Request::StartImport {
                id,
                revision,
                offer_to_storage,
            } => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                let job = self.job(id, &scope)?;
                let (seeds, scan_total) = {
                    let mut spool = job.spool.lock().map_err(|_| Error::Unavailable)?;
                    (spool.frozen_sources(revision)?, spool.flags.len())
                };
                let mut db = crate::library::profile_db::open_database(&scope.path)
                    .await
                    .map_err(|_| Error::Unavailable)?;
                let id = super::queue::enqueue(
                    &mut db,
                    scope.device,
                    id,
                    revision,
                    offer_to_storage,
                    scan_total,
                    seeds,
                )
                .await?;
                auth.wake.notice(crate::profile_work::wake::Lane::Downloads);
                Ok(Response::ImportStatus {
                    job: super::queue::status(&mut db, scope.device, Some(&id)).await?,
                })
            }
            Request::ImportStatus { id } => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                let mut db = crate::library::profile_db::open_database(&scope.path)
                    .await
                    .map_err(|_| Error::Unavailable)?;
                let id = id.map(|value| value.to_string());
                Ok(Response::ImportStatus {
                    job: super::queue::status(&mut db, scope.device, id.as_deref()).await?,
                })
            }
            Request::ControlImport {
                id,
                revision,
                action,
            } => {
                let _profile = hold_profile_scope(auth, &scope)
                    .await
                    .map_err(|_| Error::Missing)?;
                let mut db = crate::library::profile_db::open_database(&scope.path)
                    .await
                    .map_err(|_| Error::Unavailable)?;
                super::queue::control(&mut db, scope.device, id, revision, action).await?;
                auth.wake.notice(crate::profile_work::wake::Lane::Downloads);
                Ok(Response::ImportStatus {
                    job: super::queue::status(&mut db, scope.device, Some(&id.to_string())).await?,
                })
            }
            Request::Cancel { id } => {
                self.job(id, &scope)?
                    .canceled
                    .store(true, Ordering::Release);
                Ok(Response::Stopped)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_profile_cannot_reopen_a_review_by_id() {
        let scope = ProfileScope {
            path: "profile-a".into(),
            device: Uuid::new_v4(),
        };
        let id = Uuid::new_v4();
        let job = Arc::new(Job {
            id,
            scope: scope.clone(),
            canceled: AtomicBool::new(false),
            spool: Mutex::new(Spool::new().unwrap()),
        });
        let service = Service {
            current: Mutex::new(Some(Arc::clone(&job))),
            picking: AtomicBool::new(false),
        };
        assert!(service.job(id, &scope).is_ok());
        let different = ProfileScope {
            path: "profile-b".into(),
            device: scope.device,
        };
        assert!(matches!(service.job(id, &different), Err(Error::Missing)));
        assert!(job.canceled.load(Ordering::Acquire));
        assert!(matches!(service.job(id, &scope), Err(Error::Missing)));
    }

    #[test]
    fn only_basenames_and_bounded_pages_leave_the_spool() {
        let mut spool = Spool::new().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let selection = (0..51)
            .map(|i| folder.path().join(format!("absent-{i}.mp3")))
            .collect::<Vec<_>>();
        let end = scan_with_paths(
            &selection,
            || false,
            |path, root, row| spool.write(path, root, row).is_ok(),
        );
        spool.end = Some(end);
        let Response::Page {
            items,
            offset,
            total,
            end,
        } = spool.page(50).unwrap()
        else {
            panic!("page expected");
        };
        assert_eq!(
            (items.len(), offset, total, end),
            (1, 50, 51, Some(ScanEnd::Completed))
        );
        assert_eq!(items[0]["name"], "absent-50.mp3");
        assert!(items[0].get("path").is_none());
        let Response::Page { items, .. } = spool.page(0).unwrap() else {
            panic!("page expected");
        };
        assert_eq!(items.len(), PAGE);
    }
}
