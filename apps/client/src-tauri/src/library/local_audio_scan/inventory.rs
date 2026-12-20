use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use meowwave_native_music::local_audio_scan::{scan, Issue, ScanEnd, ScanRow};
use tauri::AppHandle;
use uuid::Uuid;

use super::{picker, review, AuthClient, Error, Request, Response, Service};
use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};

const PAGE: usize = 50;
const MAX_ROW_BYTES: usize = 128 * 1024;
const MAX_SPOOL_BYTES: u64 = 128 * 1024 * 1024;

struct Spool {
    file: File,
    rows: Vec<(u64, usize)>,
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
            end: None,
            limit_hit: false,
            flags: Vec::new(),
            review: review::Draft::default(),
        })
    }

    fn write(&mut self, row: ScanRow) -> Result<(), Error> {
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
        let row = serde_json::to_vec(&row).map_err(|_| Error::Unavailable)?;
        if row.len() > MAX_ROW_BYTES {
            return Err(Error::Unavailable);
        }
        let offset = self
            .file
            .seek(SeekFrom::End(0))
            .map_err(|_| Error::Unavailable)?;
        if offset.saturating_add(row.len() as u64) > MAX_SPOOL_BYTES {
            self.limit_hit = true;
            return Err(Error::Unavailable);
        }
        self.file.write_all(&row).map_err(|_| Error::Unavailable)?;
        self.rows.push((offset, row.len()));
        self.flags.push(flag);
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
                    let end = scan(
                        &paths,
                        || job.canceled.load(Ordering::Acquire),
                        |row| {
                            job.spool
                                .lock()
                                .ok()
                                .is_some_and(|mut spool| spool.write(row).is_ok())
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
        let end = scan(&selection, || false, |row| spool.write(row).is_ok());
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
