use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    connection::{decode, server_origin, Credentials},
    Result, Storage,
};

#[derive(Default)]
pub(super) struct Inventory {
    after: Option<String>,
    observations: Vec<Observation>,
}

#[derive(Deserialize)]
struct Reply {
    objects: Vec<Object>,
}

#[derive(Deserialize)]
struct Object {
    object_key: String,
    size_bytes: i64,
    audio: bool,
    artwork: bool,
    verified_at: Option<i64>,
}

#[derive(Serialize)]
struct Observation {
    object_key: String,
    size_bytes: i64,
    status: &'static str,
    observed_at: Option<i64>,
}

impl Inventory {
    pub(super) async fn step(
        &mut self,
        storage: &Storage,
        client: &Client,
        credentials: &Credentials,
    ) -> Result<()> {
        let endpoint = server_origin(&credentials.server)?.join("/v1/storage/inventory")?;
        let response = client
            .post(endpoint)
            .bearer_auth(&credentials.credential)
            .json(&json!({
                "generation": credentials.generation,
                "after": self.after,
                "observations": self.observations,
            }))
            .send()
            .await
            .map_err(|_| "inventory request failed")?;
        if !response.status().is_success() {
            return Err("inventory request rejected".into());
        }
        let reply: Reply = decode(response).await?;
        let after = reply.objects.last().map(|item| item.object_key.clone());
        let mut observations = Vec::new();
        for item in reply.objects {
            let mut status = "ready";
            if !item.audio && !item.artwork {
                status = "missing";
            }
            for (kind, linked) in [("audio", item.audio), ("artwork", item.artwork)] {
                if !linked {
                    continue;
                }
                let path = storage.object_path(kind, &item.object_key).await?;
                let observed = Storage::inspect_object(
                    &path,
                    &item.object_key,
                    u64::try_from(item.size_bytes)?,
                )
                .await
                .unwrap_or("corrupt");
                storage
                    .record(kind, &item.object_key, item.size_bytes, observed)
                    .await?;
                if observed == "corrupt" {
                    status = "corrupt";
                } else if observed == "missing" && status != "corrupt" {
                    status = "missing";
                }
            }
            observations.push(Observation {
                object_key: item.object_key,
                size_bytes: item.size_bytes,
                status,
                observed_at: item.verified_at,
            });
        }
        self.after = after;
        self.observations = observations;
        Ok(())
    }
}
