use super::*;

#[test]
fn batches_large_listening_payloads_within_the_request_limit() {
    let device = Uuid::new_v4();
    let ranges: Vec<_> = (0..512)
        .map(|index| {
            let start = 10_000_000 + index * 1000;
            json!({"start_ms":start,"end_ms":start + 500})
        })
        .collect();
    let edits: Vec<_> = (1..=BATCH_LIMIT)
        .map(|local_seq| {
            let event = Uuid::new_v4();
            PendingEdit {
                local_seq,
                op_id: event.to_string(),
                id: format!("{device}/{event}"),
                kind: "listening_event".to_owned(),
                payload: json!({"event_id":event,"ranges":ranges}).to_string(),
                base_version: 0,
            }
        })
        .collect();
    let mut next = 0;
    while next < edits.len() {
        let (body, count) = encode_batch(&edits[next..]).unwrap();
        assert!(body.len() <= REQUEST_LIMIT);
        assert!(count < edits.len());
        let parsed: Value = serde_json::from_str(&body).unwrap();
        let operations = parsed["operations"].as_array().unwrap();
        assert_eq!(operations.len(), count);
        for (operation, edit) in operations.iter().zip(&edits[next..next + count]) {
            assert_eq!(operation["local_seq"], edit.local_seq);
            assert_eq!(operation["op_id"], edit.op_id);
            assert_eq!(operation["entity_id"], edit.op_id);
        }
        next += count;
    }
}
