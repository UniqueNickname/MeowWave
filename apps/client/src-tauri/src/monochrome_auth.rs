//! Interactive authentication only. Audio acquisition belongs to Storage.
use meowwave_native_music::MusicError;
use std::sync::Mutex;
use tauri::{State, WebviewWindow};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{auth::AuthClient, library::local_profile::profile_scope};

struct Pending {
    id: Uuid,
    sender: oneshot::Sender<Option<String>>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

// The challenge is performed by the person in the provider's own iframe.
// Only a message from that exact frame/origin can complete this interaction.
const SCRIPT: &str = r#"
(() => {
  const operation = '__OPERATION__';
  const OVERLAY_ID = 'meowwave-turnstile-overlay';
  if (document.getElementById(OVERLAY_ID)) return;
  const overlay = document.createElement('div');
  overlay.id = OVERLAY_ID;
  overlay.dataset.operation = operation;
  overlay.style.cssText = 'position:fixed;inset:0;z-index:2147483000;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.5);';
  const panel = document.createElement('div');
  panel.style.cssText = 'display:flex;flex-direction:column;align-items:center;gap:1rem;padding:1.5rem;background:var(--color-elevated,#16161c);color:var(--color-text-primary,#fff);border-radius:1rem;';
  const title = document.createElement('div');
  title.textContent = 'Monochrome';
  const frame = document.createElement('iframe');
  frame.src = 'https://monochrome.st/challenge';
  frame.style.cssText = 'width:304px;height:74px;border:0;';
  const finish = (token, notify = true) => {
    window.removeEventListener('message', onMessage);
    overlay.remove();
    if (notify) window.__TAURI_INTERNALS__.invoke('monochrome_challenge_done', { operation, token });
  };
  const onMessage = (event) => {
    if (event.origin !== 'https://monochrome.st' || event.source !== frame.contentWindow) return;
    const data = event.data;
    if (!data || data.type !== 'monochrome-challenge') return;
    if (data.state !== 'done' && data.state !== 'error') return;
    finish(data.state === 'done' && typeof data.token === 'string' ? data.token : null);
  };
  overlay.addEventListener('click', event => { if (event.target === overlay) finish(null); });
  overlay.addEventListener('meowwave-close', () => finish(null, false), { once: true });
  window.addEventListener('message', onMessage);
  panel.append(title, frame);
  overlay.appendChild(panel);
  document.body.appendChild(overlay);
})();
"#;

struct Interaction {
    id: Uuid,
    window: WebviewWindow,
}

fn take_pending(operation: Uuid) -> Option<Pending> {
    let mut pending = PENDING.lock().ok()?;
    if pending.as_ref()?.id != operation {
        return None;
    }
    pending.take()
}

impl Drop for Interaction {
    fn drop(&mut self) {
        drop(take_pending(self.id));
        let _ = self.window.eval(format!(
            "(()=>{{const el=document.getElementById('meowwave-turnstile-overlay');if(el?.dataset.operation==='{}')el.dispatchEvent(new Event('meowwave-close'));}})();",
            self.id
        ));
    }
}

#[tauri::command]
pub(crate) fn monochrome_challenge_done(
    window: WebviewWindow,
    operation: Uuid,
    token: Option<String>,
) {
    if window.label() != "main" {
        return;
    }
    if let Some(p) = take_pending(operation) {
        let _ = p
            .sender
            .send(token.filter(|t| !t.is_empty() && t.len() <= 4096));
    }
}

#[tauri::command]
pub(crate) async fn monochrome_authorize_storage(
    auth: State<'_, AuthClient>,
    window: WebviewWindow,
) -> Result<(), MusicError> {
    if window.label() != "main" || !cfg!(windows) {
        return Err(MusicError::ProviderUnavailable);
    }
    let expected = profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    let id = Uuid::new_v4();
    let (sender, receiver) = oneshot::channel();
    {
        let mut pending = PENDING.lock().map_err(|_| MusicError::ProviderFailed)?;
        if pending.is_some() {
            return Err(MusicError::DiscoveryBusy);
        }
        *pending = Some(Pending { id, sender });
    }
    let _interaction = Interaction {
        id,
        window: window.clone(),
    };
    window
        .eval(SCRIPT.replace("__OPERATION__", &id.to_string()))
        .map_err(|_| MusicError::ProviderFailed)?;
    let mut receiver = receiver;
    let deadline = tokio::time::sleep(std::time::Duration::from_secs(180));
    tokio::pin!(deadline);
    let token = loop {
        tokio::select! {
            result = &mut receiver => break result
                .map_err(|_| MusicError::ProviderFailed)?
                .ok_or(MusicError::ProviderAuthenticationRequired)?,
            _ = &mut deadline => return Err(MusicError::ProviderTimeout),
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {
                if profile_scope(&auth).await.ok().as_ref() != Some(&expected) {
                    return Err(MusicError::AuthRequired);
                }
            }
        }
    };
    if profile_scope(&auth).await.ok().as_ref() != Some(&expected) {
        return Err(MusicError::AuthRequired);
    }
    let (session, expires_at) = meowwave_native_music::exchange_challenge(&token).await?;
    let mut current = auth.lock_session().await;
    let account = current
        .as_mut()
        .filter(|account| {
            account.can_read_offline()
                && account.device == expected.device
                && crate::library::profile_db::profile_path(
                    &auth.data_root,
                    &account.origin,
                    account.user.id,
                )
                .ok()
                .as_ref()
                    == Some(&expected.path)
        })
        .ok_or(MusicError::AuthRequired)?;
    let _: serde_json::Value = account
        .request_json(&auth, "v1/storage/monochrome-session", 1024, |url| {
            auth.http
                .post(url)
                .json(&serde_json::json!({"session":session,"expires_at":expires_at}))
        })
        .await
        .map_err(|_| MusicError::ProviderFailed)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_current_interactive_request_can_consume_a_token() {
        let id = Uuid::new_v4();
        let (sender, receiver) = oneshot::channel();
        *PENDING.lock().unwrap() = Some(Pending { id, sender });
        assert!(take_pending(Uuid::new_v4()).is_none());
        let current = take_pending(id).unwrap();
        current.sender.send(Some("synthetic-token".into())).unwrap();
        assert_eq!(
            receiver.blocking_recv().unwrap().as_deref(),
            Some("synthetic-token")
        );
        assert!(take_pending(id).is_none());
    }
}
