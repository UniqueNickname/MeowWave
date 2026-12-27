//! Only select compiled page origins. Operators cannot supply network destinations.
use crate::provider_registry::{HITMOS_MIRRORS, HITMOS_PAGE_HOST, HITMOS_REDIRECT_HOSTS};
use std::sync::RwLock;

pub const HOSTS: [&str; 6] = [
    HITMOS_MIRRORS[0],
    HITMOS_PAGE_HOST,
    HITMOS_MIRRORS[1],
    HITMOS_REDIRECT_HOSTS[0],
    HITMOS_MIRRORS[2],
    HITMOS_REDIRECT_HOSTS[1],
];

pub fn valid(hosts: &[String]) -> bool {
    hosts.len() <= HOSTS.len()
        && hosts
            .iter()
            .enumerate()
            .all(|(i, host)| HOSTS.contains(&host.as_str()) && !hosts[..i].contains(host))
}

static ACTIVE: RwLock<Option<Vec<&'static str>>> = RwLock::new(None);

pub(crate) fn install(hosts: Option<&[String]>) {
    let selected = hosts.map(|values| {
        values
            .iter()
            .filter_map(|host| HOSTS.iter().copied().find(|&known| known == host))
            .collect()
    });
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = selected;
}

pub(crate) fn ordered() -> Vec<&'static str> {
    ACTIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| HITMOS_MIRRORS.to_vec())
}

pub(crate) fn allowed(host: &str) -> bool {
    ACTIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_deref()
        .unwrap_or(&HOSTS)
        .contains(&host)
}

pub async fn check(host: &str) -> Result<u16, crate::MusicError> {
    if !HOSTS.contains(&host) {
        return Err(crate::MusicError::ProviderFailed);
    }
    let url = reqwest::Url::parse(&format!("https://{host}/search?q=test"))
        .map_err(|_| crate::MusicError::ProviderFailed)?;
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|_| crate::MusicError::ProviderFailed)?
        .get(url)
        .send()
        .await
        .map_err(|_| crate::MusicError::ProviderFailed)?;
    Ok(response.status().as_u16())
}
