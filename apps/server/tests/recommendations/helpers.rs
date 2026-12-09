use super::support::call;
use axum::http::Method;
use axum::http::StatusCode;
use axum::Router;
use serde_json::{json, Value};

pub(super) async fn collections(app: &Router, token: &str, query: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/me/recommendations/collections{query}"),
        Some(token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}
pub(super) fn kind_of(items: &Value, kind: &str) -> Value {
    items["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == kind)
        .cloned()
        .unwrap_or(Value::Null)
}
pub(super) async fn all_items(
    app: &Router,
    token: &str,
    collection_id: &str,
    page_size: u8,
) -> Vec<Value> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let query = match &cursor {
            Some(cursor) => format!("?limit={page_size}&cursor={cursor}"),
            None => format!("?limit={page_size}"),
        };
        let (status, body) = call(
            app,
            Method::GET,
            &format!("/v1/me/recommendations/collections/{collection_id}/items{query}"),
            Some(token),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        items.extend(body["items"].as_array().unwrap().iter().cloned());
        match (body["has_more"].as_bool(), body["next_cursor"].as_str()) {
            (Some(true), Some(next)) => cursor = Some(next.to_owned()),
            _ => break,
        }
    }
    items
}
pub(super) fn familiar_positions(items: &[Value], familiar: &[&str]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| familiar.contains(&item["recording_id"].as_str().unwrap()))
        .map(|(index, _)| index)
        .collect()
}
pub(super) fn item_ids(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap().to_owned())
        .collect()
}
// Упорядоченные recording_id элементов тематической коллекции шаблона.
pub(super) async fn thematic_items(app: &Router, token: &str, template: &str) -> Vec<String> {
    let list = collections(app, token, "?kind=thematic").await;
    let collection = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["template_id"] == json!(template))
        .cloned()
        .unwrap_or_else(|| panic!("нет коллекции шаблона {template}"));
    all_items(app, token, collection["id"].as_str().unwrap(), 50)
        .await
        .iter()
        .map(|item| item["recording_id"].as_str().unwrap().to_owned())
        .collect()
}
