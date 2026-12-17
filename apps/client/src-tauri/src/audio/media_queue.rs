use std::collections::VecDeque;

use super::{MediaAck, MediaBatch, MediaCommand, MediaEvent};
use uuid::Uuid;

const CAPACITY: usize = 32;

/// The callback thread writes and the engine publishes a repeatable snapshot.
/// Only a matching acknowledgement releases entries; reading is non-destructive.
pub(super) struct MediaQueue {
    id: Uuid,
    source: Option<Uuid>,
    accepted: u32,
    dropped: u32,
    events: VecDeque<MediaEvent>,
}

impl MediaQueue {
    pub(super) fn new(id: Uuid) -> Self {
        Self {
            id,
            source: None,
            accepted: 0,
            dropped: 0,
            events: VecDeque::with_capacity(CAPACITY),
        }
    }

    pub(super) fn set_source(&mut self, track_id: Option<Uuid>) {
        self.source = track_id;
    }

    pub(super) fn push(&mut self, track_id: Uuid, command: MediaCommand) {
        if self.source != Some(track_id) {
            return;
        }
        if self.events.len() == CAPACITY || self.accepted == u32::MAX {
            // Keep the accepted prefix immutable; reject the newest input.
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.accepted += 1;
        self.events.push_back(MediaEvent {
            sequence: self.accepted,
            command,
        });
    }

    pub(super) fn acknowledge(&mut self, ack: MediaAck) {
        if ack.queue_id == self.id && ack.through <= self.accepted {
            while self
                .events
                .front()
                .is_some_and(|event| event.sequence <= ack.through)
            {
                self.events.pop_front();
            }
        }
    }

    pub(super) fn snapshot(&self) -> MediaBatch {
        MediaBatch {
            queue_id: self.id,
            events: self.events.iter().copied().collect(),
            dropped: self.dropped,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_mixed_order_until_acknowledged_and_rejects_stale_cursors() {
        let id = Uuid::from_u128(1);
        let mut queue = MediaQueue::new(id);
        queue.set_source(Some(id));
        for command in [
            MediaCommand::Next,
            MediaCommand::Previous,
            MediaCommand::Next,
        ] {
            queue.push(id, command);
        }
        let initial = queue.snapshot().events;
        assert_eq!(queue.snapshot().events, initial);
        assert_eq!(
            initial.iter().map(|e| e.command).collect::<Vec<_>>(),
            [
                MediaCommand::Next,
                MediaCommand::Previous,
                MediaCommand::Next
            ]
        );
        for ack in [
            MediaAck {
                queue_id: Uuid::from_u128(2),
                through: 3,
            },
            MediaAck {
                queue_id: id,
                through: 4,
            },
        ] {
            queue.acknowledge(ack);
            assert_eq!(queue.snapshot().events, initial);
        }
        for through in [2, 1, 2] {
            queue.acknowledge(MediaAck {
                queue_id: id,
                through,
            });
            assert_eq!(queue.snapshot().events, initial[2..]);
        }
    }

    #[test]
    fn overflow_rejects_newest_without_mutating_the_accepted_prefix() {
        let id = Uuid::from_u128(1);
        let mut queue = MediaQueue::new(id);
        queue.set_source(Some(id));
        for _ in 0..CAPACITY {
            queue.push(id, MediaCommand::Previous);
        }
        let accepted = queue.snapshot().events;
        queue.push(id, MediaCommand::Next);
        assert_eq!(queue.snapshot().events, accepted);
        assert_eq!(queue.snapshot().dropped, 1);
        queue.acknowledge(MediaAck {
            queue_id: id,
            through: 1,
        });
        queue.push(id, MediaCommand::Next);
        let batch = queue.snapshot();
        assert_eq!(batch.events.len(), CAPACITY);
        assert_eq!(batch.events.last().unwrap().sequence, CAPACITY as u32 + 1);
        assert_eq!(batch.events.last().unwrap().command, MediaCommand::Next);
        assert_eq!(batch.dropped, 1);
    }

    #[test]
    fn handoff_keeps_admitted_commands_and_rejects_late_callbacks_from_old_track() {
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        let id = Uuid::from_u128(3);
        let mut queue = MediaQueue::new(id);
        queue.set_source(Some(first));
        // A key can arrive after the first IPC read, but before stop.
        assert!(queue.snapshot().events.is_empty());
        queue.push(first, MediaCommand::Next);
        queue.set_source(None);
        queue.push(first, MediaCommand::Previous);
        queue.set_source(Some(second));
        queue.push(first, MediaCommand::Previous);
        queue.push(second, MediaCommand::Next);
        let batch = queue.snapshot();
        assert_eq!(batch.queue_id, id);
        assert_eq!(batch.events.len(), 2);
        assert!(batch
            .events
            .iter()
            .all(|event| event.command == MediaCommand::Next));
        assert_eq!(batch.dropped, 0);
    }

    #[test]
    fn ipc_action_keeps_legacy_snapshot_and_stop_and_scope_is_typed() {
        use crate::audio::Action;

        let snapshot = serde_json::from_str::<Action>(r#"{"kind":"snapshot"}"#).unwrap();
        assert!(matches!(snapshot, Action::Snapshot { media_ack: None }));
        let stop = serde_json::from_str::<Action>(r#"{"kind":"stop"}"#).unwrap();
        assert!(matches!(stop, Action::Stop { media_from: None }));
        let id = Uuid::from_u128(1);
        let snapshot = serde_json::from_value::<Action>(serde_json::json!({
            "kind": "snapshot", "media_ack": { "queue_id": id, "through": 1 }
        }))
        .unwrap();
        assert!(
            matches!(snapshot, Action::Snapshot { media_ack: Some(ack) } if ack.queue_id == id && ack.through == 1)
        );
        let stop = serde_json::from_value::<Action>(
            serde_json::json!({ "kind": "stop", "media_from": id }),
        )
        .unwrap();
        assert!(matches!(stop, Action::Stop { media_from: Some(from) } if from == id));

        let mut queue = MediaQueue::new(id);
        queue.set_source(Some(id));
        queue.push(id, MediaCommand::Next);
        assert_eq!(
            serde_json::to_value(queue.snapshot()).unwrap(),
            serde_json::json!({
                "queue_id": id, "dropped": 0, "events": [{ "sequence": 1, "command": "next" }]
            })
        );
    }
}
