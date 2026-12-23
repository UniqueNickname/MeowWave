use super::*;

#[derive(Deserialize, Serialize)]
pub(crate) struct LikeView {
    active: bool,
    version: i64,
    pending: bool,
    conflict: bool,
}

impl<I: SyncIo> AccountCore<'_, I> {
    pub(crate) fn set_like(&self, entity: Uuid, active: bool) -> Result<LikeView> {
        let (file, _) = self.load()?;
        let session = file
            .session
            .as_ref()
            .filter(|s| s.can_read_offline())
            .ok_or(AccountError("AUTH_FORBIDDEN"))?;
        if entity.is_nil() {
            return Err(AccountError::UNEXPECTED);
        }
        let reply = self.0.project(
            session.server,
            session.user.id,
            "enqueue_like",
            json!({
                "entity_id":entity,"active":active,"op_id":Uuid::new_v4()
            }),
        )?;
        serde_json::from_value(reply).map_err(|_| AccountError("SYNC_STORAGE_UNAVAILABLE"))
    }

    pub(crate) fn like_state(&self, entity: Uuid) -> Result<LikeView> {
        let (file, _) = self.load()?;
        let session = file
            .session
            .as_ref()
            .filter(|s| s.can_read_offline())
            .ok_or(AccountError("AUTH_FORBIDDEN"))?;
        let reply = self.0.project(
            session.server,
            session.user.id,
            "like_state",
            json!({"entity_id":entity}),
        )?;
        serde_json::from_value(reply).map_err(|_| AccountError("SYNC_STORAGE_UNAVAILABLE"))
    }

    pub(super) fn replay(&self, file: &mut AccountFile) -> Result<()> {
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        let pending = self
            .0
            .project(session.server, session.user.id, "pending", json!({}))?;
        let operations = pending["operations"]
            .as_array()
            .ok_or(AccountError::UNEXPECTED)?;
        if operations.is_empty() {
            return Ok(());
        }
        if operations.len() > 25 || operations.iter().any(|op| op["kind"] == "storage_audio") {
            return Err(AccountError::UNEXPECTED);
        }
        let replay = self.fetch::<Value>(
            file,
            "v1/sync/push",
            "POST",
            None,
            Some(&json!({"operations":operations})),
        )?;
        let receipts = replay["receipts"]
            .as_array()
            .ok_or(AccountError::UNEXPECTED)?;
        if receipts.len() != operations.len() {
            return Err(AccountError::UNEXPECTED);
        }
        for (operation, receipt) in operations.iter().zip(receipts) {
            let status = receipt["status"].as_str().ok_or(AccountError::UNEXPECTED)?;
            if receipt["op_id"] != operation["op_id"]
                || !matches!(
                    status,
                    "applied" | "duplicate" | "conflict" | "rejected" | "blocked"
                )
                || (!matches!(operation["kind"].as_str(), Some("listening_event"))
                    && matches!(status, "applied" | "duplicate")
                    && receipt["version"].as_i64().is_none_or(|v| v < 0))
            {
                return Err(AccountError::UNEXPECTED);
            }
        }
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        self.0.project(
            session.server,
            session.user.id,
            "receipts",
            json!({"receipts":receipts}),
        )?;
        Ok(())
    }
}
