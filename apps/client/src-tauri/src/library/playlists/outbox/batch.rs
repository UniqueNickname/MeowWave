use super::{AuthError, PendingEdit, REQUEST_LIMIT};

pub(in crate::library::playlists::outbox) fn encode_batch(
    batch: &[PendingEdit],
) -> Result<(String, usize), AuthError> {
    let mut body = String::from(r#"{"operations":["#);
    let mut count = 0;
    for edit in batch {
        let operation = edit.request()?.to_string();
        let separator = usize::from(count > 0);
        if body.len() + separator + operation.len() + 2 > REQUEST_LIMIT {
            break;
        }
        if count > 0 {
            body.push(',');
        }
        body.push_str(&operation);
        count += 1;
    }
    if count == 0 {
        return Err(AuthError::SyncStorageUnavailable);
    }
    body.push_str("]}");
    Ok((body, count))
}
