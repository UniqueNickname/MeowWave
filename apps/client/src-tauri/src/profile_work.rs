//! In-memory native work slots. Domain code owns transitions; no network or DB operations here.
use std::time::{Duration, Instant};

use reqwest::Url;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

#[cfg(windows)]
use std::{collections::HashSet, path::PathBuf};

#[derive(Default)]
pub(crate) struct ProfileWork {
    pub(crate) snapshot: tokio::sync::Mutex<()>,
    pub(crate) yandex: tokio::sync::Mutex<YandexState>,
    #[cfg(windows)]
    pub(crate) youtube_account: tokio::sync::Mutex<Option<YoutubePending>>,
    #[cfg(windows)]
    pub(crate) analysis_activity: std::sync::Mutex<Activity>,
}

#[cfg(windows)]
pub(crate) const MAX_ANALYSIS_PARALLELISM: u8 = 20;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Owner(pub(crate) Url, pub(crate) Uuid, pub(crate) Uuid);

#[cfg(windows)]
pub(crate) type YoutubePending = (Owner, std::sync::Arc<std::sync::atomic::AtomicBool>);

#[derive(Deserialize, Serialize)]
pub(crate) struct Link {
    pub(crate) token: Zeroizing<String>,
    pub(crate) uid: String,
    pub(crate) login: String,
}

pub(crate) struct Pending {
    pub(crate) code: Zeroizing<String>,
    pub(crate) expires: Instant,
    pub(crate) next_poll: Instant,
    pub(crate) interval: Duration,
    pub(crate) remember: bool,
}

#[derive(Default)]
pub(crate) struct YandexState {
    pub(crate) owner: Option<Owner>,
    pub(crate) link: Option<Link>,
    pub(crate) pending: Option<Pending>,
}

#[cfg(windows)]
#[derive(Default)]
pub(crate) struct Activity {
    pub(crate) current: Option<Current>,
}

#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct Track {
    pub(crate) id: Uuid,
    pub(crate) phase: &'static str,
}

#[cfg(windows)]
pub(crate) struct Current {
    pub(crate) path: PathBuf,
    pub(crate) device: Uuid,
    pub(crate) model_key: Option<String>,
    pub(crate) phase: &'static str,
    pub(crate) slots: [Option<Track>; MAX_ANALYSIS_PARALLELISM as usize],
    pub(crate) claims: HashSet<Uuid>,
    pub(crate) parallelism: u8,
    pub(crate) server_limit: Option<u8>,
    pub(crate) flow_started: Instant,
}

#[cfg(windows)]
pub(crate) mod wake;
