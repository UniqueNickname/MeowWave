//! Recognize pre-rename device UUIDs using the first login's immutable key.
//! The client-supplied installation and origin only choose a device ID after
//! the user's credential has been authenticated, never authorize an account.
use super::*;

impl Device {
    pub(crate) fn android_identity(installation: Uuid, user_id: &str) -> Uuid {
        Uuid::new_v5(
            &installation,
            format!("meowwave/android\0{user_id}").as_bytes(),
        )
    }

    pub(crate) async fn resolve_identity(
        &mut self,
        connection: &mut SqliteConnection,
        user: &User,
        username_key: &str,
    ) -> Result<(), AuthFailure> {
        // New Android clients identify the installation, never an address or
        // username. Pairing and manual login derive exactly the same device.
        if !self.is_windows() && self.origin.is_none() {
            if let Some(installation) = self.installation_id {
                self.id = Self::android_identity(installation, &user.id);
            }
            return Ok(());
        }
        let (Some(install), Some(origin)) = (self.installation_id, self.origin.as_deref()) else {
            return Ok(()); // Existing client protocol.
        };
        let derive = |key: &str| Uuid::new_v5(&install, format!("{origin}\0{key}").as_bytes());
        if derive(username_key) != self.id {
            return Err(AuthFailure::Validation);
        }
        let immutable: Option<String> =
            sqlx::query_scalar("SELECT username_key FROM user_device_name_seeds WHERE user_id=?")
                .bind(&user.id)
                .fetch_optional(&mut *connection)
                .await?;
        let legacy = derive(immutable.as_deref().unwrap_or(username_key));
        // Account UUID fallback when a freed login has been reused by a
        // different account on the same installation. The NUL namespace
        // cannot be a valid user name.
        let stable = derive(&format!("\0{}", user.id));
        let mut legacy_occupied = false;
        for candidate in [legacy, stable, self.id] {
            let owner: Option<String> =
                sqlx::query_scalar("SELECT user_id FROM devices WHERE id=?")
                    .bind(candidate.to_string())
                    .fetch_optional(&mut *connection)
                    .await?;
            if owner.as_deref() == Some(user.id.as_str()) {
                // Includes revoked devices, so relogin cannot bypass revocation.
                self.id = candidate;
                return Ok(());
            }
            if candidate == legacy && owner.is_some() {
                legacy_occupied = true;
            }
        }
        self.id = if legacy_occupied { stable } else { legacy };
        Ok(())
    }
}
