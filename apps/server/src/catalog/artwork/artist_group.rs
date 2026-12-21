use uuid::Uuid;

use super::{manual, AuthFailure, Catalog, Image};
use crate::catalog::artwork_override::{artist_choices, Current, Kind, Target};

pub(super) async fn public(
    catalog: &Catalog,
    artist: Uuid,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    let Some(policy) = crate::source_policy::server_rules(&catalog.database).await else {
        return Ok(None);
    };
    let choices = {
        let mut db = catalog.database.acquire().await?;
        artist_choices(
            &mut db,
            Target {
                kind: Kind::Artist,
                id: artist,
            },
            &policy,
        )
        .await?
    };
    let mut upstream_failed = false;
    for selection in choices {
        let candidate = Current {
            selection: Some(selection),
            ..Current::default()
        };
        match manual::fetch(catalog, &candidate, account).await {
            Ok(Some(image)) => return Ok(Some(image)),
            Ok(None) => {}
            Err(AuthFailure::Unavailable) => upstream_failed = true,
            Err(error) => return Err(error),
        }
    }
    if upstream_failed {
        // An outage must not produce a 204 that evicts the device's cover.
        Err(AuthFailure::Unavailable)
    } else {
        Ok(None)
    }
}
