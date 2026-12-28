use std::cell::RefCell;

use super::*;
use crate::android_account_core::{tests::FakeIo, VaultRead};

type RequestRecord = (String, Option<Uuid>, Option<Value>);

struct StoreTest {
    auth: FakeIo,
    state: RefCell<Value>,
    calls: RefCell<Vec<RequestRecord>>,
    pending: RefCell<Vec<Value>>,
    liked: RefCell<bool>,
    actions: RefCell<Vec<String>>,
    args: RefCell<Value>,
    personal_cache: RefCell<std::collections::HashMap<String, Value>>,
}
impl StoreTest {
    fn new() -> Self {
        Self {
            auth: FakeIo::new(),
            state: RefCell::new(json!({})),
            calls: RefCell::new(vec![]),
            pending: RefCell::new(vec![]),
            liked: RefCell::new(false),
            actions: RefCell::new(vec![]),
            args: RefCell::new(Value::Null),
            personal_cache: RefCell::new(Default::default()),
        }
    }
    fn login(&self, server: Uuid, account: Uuid) {
        let core = AccountCore(self);
        core.status().unwrap();
        self.auth.identity(server);
        self.auth
            .reply(200, self.auth.session(account, false, 1, 'A'));
        core.login(
            "https://music.example.test/",
            "Listener",
            "PasswordValid123",
        )
        .unwrap();
    }
    fn profile(&self, server: Uuid, account: Uuid) {
        self.auth.identity(server);
        self.auth.reply(
            200,
            json!({"id":account,"username":"Listener","status":"active"}),
        );
    }
}
impl AccountIo for StoreTest {
    fn purge_profile(&self, _: Uuid, _: Uuid) -> Result<()> {
        self.actions.borrow_mut().push("purge".into());
        self.state.replace(json!({}));
        self.personal_cache.borrow_mut().clear();
        Ok(())
    }
    fn read(&self) -> Result<VaultRead> {
        self.auth.read()
    }
    fn write(&self, value: &str) -> Result<()> {
        self.auth.write(value)
    }
    fn request(
        &self,
        method: &str,
        url: &Url,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<HttpReply> {
        self.auth.request(method, url, bearer, body)
    }
}
impl SyncIo for StoreTest {
    fn sync_request(
        &self,
        method: &str,
        url: &Url,
        token: &str,
        id: Option<Uuid>,
        body: Option<&Value>,
        _: usize,
    ) -> Result<HttpReply> {
        self.calls
            .borrow_mut()
            .push((url.to_string(), id, body.cloned()));
        self.auth.request(method, url, Some(token), body)
    }
    fn project(&self, _server: Uuid, _account: Uuid, action: &str, args: Value) -> Result<Value> {
        self.actions.borrow_mut().push(action.into());
        self.args.replace(args.clone());
        let mut state = self.state.borrow_mut();
        match action {
            "state" => {}
            "begin" => {
                state["request_id"] = args["request_id"].clone();
            }
            "opened" => {
                state["snapshot_id"] = args["snapshot_id"].clone();
                state["snapshot_cursor"] = args["snapshot_cursor"].clone();
            }
            "stage" => {
                let count = args["rows"].as_array().unwrap().len() as u64;
                let count = state["staged_count"].as_u64().unwrap_or(0) + count;
                if args["next_page"].is_null() {
                    state["recording_count"] = json!(count);
                    state["cursor"] = state["snapshot_cursor"].clone();
                    for k in [
                        "request_id",
                        "snapshot_id",
                        "snapshot_cursor",
                        "page_cursor",
                    ] {
                        state[k] = Value::Null;
                    }
                    state["staged_count"] = json!(0);
                } else {
                    state["staged_count"] = json!(count);
                    state["page_cursor"] = args["next_page"].clone();
                }
            }
            "pull" => {
                state["cursor"] = args["next_cursor"].clone();
            }
            "enqueue_like" => {
                let op = json!({"op_id":args["op_id"],"local_seq":1,"kind":"like","entity_id":args["entity_id"],"base_version":0,"payload":{"active":args["active"]}});
                self.pending.borrow_mut().push(op);
                state["pending_count"] = json!(1);
                self.liked.replace(args["active"].as_bool().unwrap());
                return Ok(
                    json!({"active":*self.liked.borrow(),"version":0,"pending":true,"conflict":false}),
                );
            }
            "like_state" => {
                return Ok(
                    json!({"active":*self.liked.borrow(),"version":0,"pending":!self.pending.borrow().is_empty(),"conflict":false}),
                )
            }
            "pending" => return Ok(json!({"operations":*self.pending.borrow()})),
            "receipts" => {
                self.pending.borrow_mut().clear();
                state["pending_count"] = json!(0);
            }
            "collection_state" | "enqueue_collection" => {
                return Ok(
                    json!({"active":args["active"].as_bool().unwrap_or(false),"version":0,"pending":true,"conflict":false}),
                )
            }
            "playlist_mutate" | "playlist_read" => {
                return Ok(
                    json!({"playlist_id":args["entity_id"],"playlist":{"title":"List"},"items":[],"next_offset":null,"pending":true,"conflict":false}),
                )
            }
            "recording" => {
                return Ok(
                    json!({"requested_id":args["entity_id"],"canonical_id":args["entity_id"],"recording":null}),
                )
            }
            "personal_cache_write" => {
                self.personal_cache
                    .borrow_mut()
                    .insert(args["key"].as_str().unwrap().into(), args["value"].clone());
                return Ok(json!({}));
            }
            "personal_cache_read" => {
                return Ok(
                    json!({"value":self.personal_cache.borrow().get(args["key"].as_str().unwrap()).cloned()}),
                )
            }
            "remember_artwork" => return Ok(json!({})),
            "browse" => return Ok(json!({"items":[],"next_cursor":null})),
            "catalog_page" => return Ok(json!({"items":[],"next_key":null})),
            "collection_page" | "playlist_list" | "conflicts" => {
                return Ok(json!({"items":[],"next_offset":null}))
            }
            "discard_conflict" | "retry_conflict" => {}
            "discard" => {
                for k in [
                    "request_id",
                    "snapshot_id",
                    "snapshot_cursor",
                    "page_cursor",
                ] {
                    state[k] = Value::Null;
                }
                state["staged_count"] = json!(0);
            }
            _ => panic!("unexpected projection action {action}"),
        }
        Ok(state.clone())
    }
}
fn recording(seq: u64) -> Value {
    let id = Uuid::new_v4();
    json!({"seq":seq,"scope":"catalog","kind":"recording","version":1,"entity_id":id,"action":"upsert","payload":{"id":id}})
}
#[test]
fn snapshot_resumes_staging_after_restart_and_pulls_after_atomic_publish() {
    let io = StoreTest::new();
    let (server, account, snapshot) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.profile(server, account);
    io.auth
        .reply(201, json!({"id":snapshot,"snapshot_cursor":"watermark"}));
    io.auth.reply(
        200,
        json!({"items":[recording(1)],"has_more":true,"next_page_cursor":"page2"}),
    );
    let first = AccountCore(&io).sync_step().unwrap();
    assert_eq!(first.state, "syncing");
    assert_eq!(first.staged, 1);
    assert_eq!(first.recordings, 0);
    assert_eq!(
        io.calls.borrow()[0].1,
        Some(serde_json::from_value(io.state.borrow()["request_id"].clone()).unwrap())
    );
    assert!(io.calls.borrow()[0].0.contains("include_likes=true"));
    io.profile(server, account);
    io.auth.reply(
        200,
        json!({"items":[recording(2)],"has_more":false,"next_page_cursor":null}),
    );
    let second = AccountCore(&io).sync_step().unwrap();
    assert_eq!(second.recordings, 2);
    assert_eq!(second.staged, 0);
    assert_eq!(second.state, "syncing");
    assert!(io.calls.borrow().last().unwrap().0.contains("cursor=page2"));
    io.profile(server, account);
    io.auth.reply(
        200,
        json!({"items":[],"next_cursor":"new_watermark","has_more":false}),
    );
    let end = AccountCore(&io).sync_step().unwrap();
    assert_eq!(end.state, "ready");
    assert_eq!(io.state.borrow()["cursor"], "new_watermark");
}

#[test]
fn rejects_bad_snapshot_rows_and_preserves_previous_projection() {
    let io = StoreTest::new();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.state.replace(json!({"recording_count":8,"request_id":Uuid::new_v4(),"snapshot_id":Uuid::new_v4(),"snapshot_cursor":"watermark"}));
    io.profile(server, account);
    io.auth.reply(
        200,
        json!({"items":[recording(2)],"has_more":false,"next_page_cursor":null}),
    );
    assert!(matches!(
        AccountCore(&io).sync_step(),
        Err(AccountError::UNEXPECTED)
    ));
    assert_eq!(io.state.borrow()["recording_count"], 8);
    assert!(!io.actions.borrow().contains(&"stage".into()));
}
#[test]
fn outbox_keeps_uuid_after_lost_reply_and_retires_after_receipt_and_pull() {
    let io = StoreTest::new();
    let (server, account, recording) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.state.replace(json!({"cursor":"before"}));
    let liked = AccountCore(&io).set_like(recording, true).unwrap();
    assert_eq!(serde_json::to_value(liked).unwrap()["active"], true);
    assert_eq!(
        serde_json::to_value(AccountCore(&io).like_state(recording).unwrap()).unwrap()["pending"],
        true
    );
    io.profile(server, account);
    io.auth.error(AccountError("SERVER_UNREACHABLE"));
    assert!(matches!(
        AccountCore(&io).sync_step(),
        Err(AccountError("SERVER_UNREACHABLE"))
    ));
    let first = io.calls.borrow().last().unwrap().2.clone().unwrap();
    let op_id = first["operations"][0]["op_id"].clone();
    io.profile(server, account);
    io.auth.reply(
        200,
        json!({"receipts":[{"op_id":op_id,"status":"duplicate","version":1}]}),
    );
    io.auth.reply(
        200,
        json!({"items":[],"next_cursor":"after","has_more":false}),
    );
    assert_eq!(AccountCore(&io).sync_step().unwrap().state, "ready");
    assert_eq!(io.calls.borrow()[1].2.as_ref(), Some(&first));
    assert!(io.pending.borrow().is_empty());
}
#[test]
fn deleted_account_purges_profile_before_any_new_login() {
    let io = StoreTest::new();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.auth.identity(server);
    io.auth.reply(401, json!({"code":"ACCOUNT_DELETED"}));
    assert!(matches!(
        AccountCore(&io).status(),
        Err(AccountError("ACCOUNT_DELETED"))
    ));
    assert!(io.actions.borrow().contains(&"purge".into()));
    assert!(matches!(
        AccountCore(&io).status().unwrap(),
        super::super::AccountView::SignedOut
    ));
}

#[test]
fn typed_personal_mutations_validate_and_never_expose_raw_operation_api() {
    use super::mutations::{CollectionKind, ConflictStream, PlaylistMutation};
    let io = StoreTest::new();
    let (server, account, entity) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    let core = AccountCore(&io);
    core.collection_state(CollectionKind::SaveAlbum, entity)
        .unwrap();
    core.set_collection(CollectionKind::FollowArtist, entity, true)
        .unwrap();
    assert_eq!(io.args.borrow()["kind"], "follow_artist");
    let view = core
        .playlist_mutate(
            None,
            PlaylistMutation::Create {
                title: "Offline playlist".into(),
                description: None,
            },
        )
        .unwrap();
    let id: Uuid =
        serde_json::from_value(serde_json::to_value(view).unwrap()["playlist_id"].clone()).unwrap();
    assert_eq!(io.args.borrow()["kind"], "playlist_create");
    assert!(matches!(
        core.playlist_mutate(
            Some(id),
            PlaylistMutation::Edit {
                title: Some("  ".into()),
                description: None,
                cover: None
            }
        ),
        Err(AccountError("VALIDATION_FAILED"))
    ));
    core.playlist_mutate(
        Some(id),
        PlaylistMutation::Insert {
            recording_id: entity,
            after_item_id: None,
        },
    )
    .unwrap();
    let item: Uuid =
        serde_json::from_value(io.args.borrow()["payload"]["item_id"].clone()).unwrap();
    assert!(matches!(
        core.playlist_mutate(
            Some(id),
            PlaylistMutation::Move {
                item_id: item,
                after_item_id: Some(item)
            }
        ),
        Err(AccountError("VALIDATION_FAILED"))
    ));
    core.playlist_mutate(
        Some(id),
        PlaylistMutation::Move {
            item_id: item,
            after_item_id: None,
        },
    )
    .unwrap();
    core.playlist_mutate(Some(id), PlaylistMutation::Remove { item_id: item })
        .unwrap();
    core.playlist_mutate(Some(id), PlaylistMutation::Delete)
        .unwrap();
    use super::reads::{CatalogKind, LibraryCollection};
    core.recording(entity).unwrap();
    core.catalog_page(CatalogKind::Recording, None, 20).unwrap();
    core.collection_page(LibraryCollection::Like, 0, 20)
        .unwrap();
    core.playlist_read(id, 0, 20).unwrap();
    core.playlist_list(0, 20).unwrap();
    core.conflicts().unwrap();
    core.discard_conflict(ConflictStream::Like, entity).unwrap();
    core.retry_conflict(ConflictStream::Playlist, id).unwrap();
    assert_eq!(io.args.borrow()["kind"], "playlist_item");
}

#[cfg(windows)]
mod integration;

#[test]
fn listening_receipt_does_not_require_a_version_but_like_does() {
    let io = StoreTest::new();
    let (server, account, event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.state
        .replace(json!({"cursor":"before","pending_count":1}));
    io.pending.borrow_mut().push(json!({"op_id":event,"kind":"listening_event","entity_id":event,"base_version":0,"local_seq":1,"payload":{}}));
    io.profile(server, account);
    io.auth.reply(
        200,
        json!({"receipts":[{"op_id":event,"status":"applied"}]}),
    );
    io.auth.reply(
        200,
        json!({"items":[],"next_cursor":"after","has_more":false}),
    );
    assert_eq!(AccountCore(&io).sync_step().unwrap().state, "ready");
    assert!(io.pending.borrow().is_empty());

    let recording = Uuid::new_v4();
    AccountCore(&io).set_like(recording, true).unwrap();
    let id = io.pending.borrow()[0]["op_id"].clone();
    io.profile(server, account);
    io.auth
        .reply(200, json!({"receipts":[{"op_id":id,"status":"applied"}]}));
    assert!(matches!(
        AccountCore(&io).sync_step(),
        Err(AccountError::UNEXPECTED)
    ));
    assert_eq!(io.pending.borrow().len(), 1);
}

#[test]
fn android_core_never_sends_storage_population_operations() {
    let io = StoreTest::new();
    let (server, account, event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.state
        .replace(json!({"cursor":"before","pending_count":1}));
    io.pending.borrow_mut().push(json!({"op_id":event,"kind":"storage_audio","entity_id":event,"base_version":0,"local_seq":1,"payload":{"action":"explicit"}}));
    io.profile(server, account);
    assert!(matches!(
        AccountCore(&io).sync_step(),
        Err(AccountError::UNEXPECTED)
    ));
    assert_eq!(io.pending.borrow().len(), 1);
}

#[test]
fn android_browse_search_is_fixed_read_only_and_local_cursor_stays_local() {
    let io = StoreTest::new();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.login(server, account);
    io.auth.reply(200, json!({"items":[],"next_cursor":null}));
    let core = AccountCore(&io);
    let response = core
        .browse(browse::Browse::Search {
            query: "音楽 & rock".into(),
            cursor: None,
            limit: 20,
        })
        .unwrap();
    assert_eq!(response["items"], json!([]));
    let calls = io.calls.borrow();
    let (url, receipt, body) = calls.last().unwrap();
    let url = Url::parse(url).unwrap();
    assert_eq!(url.path(), "/v1/catalog/search");
    assert!(url
        .query_pairs()
        .any(|(k, v)| k == "external" && v == "false"));
    assert!(receipt.is_none() && body.is_none());
    drop(calls);
    let count = io.calls.borrow().len();
    core.browse(browse::Browse::Search {
        query: "音楽".into(),
        cursor: Some("local:20".into()),
        limit: 20,
    })
    .unwrap();
    assert_eq!(io.calls.borrow().len(), count);
    assert_eq!(io.args.borrow()["browse"]["cursor"], "local:20");
    assert_eq!(io.actions.borrow().last().unwrap(), "browse");
}

mod personal_requests;
