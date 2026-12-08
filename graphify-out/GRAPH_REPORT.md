# Graph Report - MeowWave  (2026-12-08)

## Corpus Check
- 467 files · ~254,001 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 10 file(s) not represented in the graph (top: (none) 5, .scss 3, .ico 1)

## Summary
- 4460 nodes · 10939 edges · 213 communities (200 shown, 13 thin omitted)
- Extraction: 90% EXTRACTED · 10% INFERRED · 0% AMBIGUOUS · INFERRED: 1111 edges (avg confidence: 0.83)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `86d718a1`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- json
- scheduler/queue.rs
- client/package.json
- i18n/index.ts
- sync_snapshot.rs
- AuthClient
- outbox/mod.rs
- src-tauri/src/auth.rs
- platform/index.ts
- taste.rs
- App.vue
- admin.rs
- Security Checklist
- Security Checklist
- parsers.ts
- WorkspacePage.vue
- Test-Driven Development Workflow
- Test-Driven Development Workflow
- auth/login.rs
- .agents/skills/docs-governance/scripts/audit-docs.py
- src/imports.rs
- AuthError
- local_peer
- Coding Standards & Best Practices
- Path
- Coding Standards & Best Practices
- API Design Patterns
- re
- scheduler/embedding.rs
- API Design Patterns
- push.rs
- PlaylistTracks.vue
- catalog_embeddings.rs
- AuthFailure
- config.rs
- collections/handlers.rs
- src/catalog.rs
- src/playlists.rs
- LibraryPanel.vue
- api.rs
- auth/catalog.rs
- sync/snapshots.rs
- pipeline.rs
- sync.rs
- windows.rs
- registration.rs
- auth/admin_backups.rs
- open_database
- journal.rs
- conflicts/creation.rs
- list
- .agents/skills/docs-governance/scripts/module_audit.py
- now_ms
- auth/preferences.rs
- embeddings.rs
- AudioError
- search.rs
- require_active
- seal
- DATABASE_SERVER.md
- collection.rs
- catalog_releases.rs
- start_stream
- proposals.rs
- set
- admin_accounts.rs
- Machine Learning Engineering Workflow
- AccountDevices.vue
- vue-i18n
- outbox/tests/mod.rs
- stats.rs
- Machine Learning Engineering Workflow
- sync/availability.rs
- TRACEABILITY.md
- me_collections.rs
- DECISIONS.md
- Domain Context and Decision Handoff
- vue
- Action
- convergence.rs
- Pool
- restore.rs
- listening.rs
- Domain Context and Decision Handoff
- steps
- offline.rs
- tauri.conf.json
- auth/refresh.rs
- path
- tests/admin_backups.rs
- tests/admin_jobs.rs
- restore_apply.rs
- REPORT.md
- E2E Testing Patterns
- AudioService
- apply
- next.rs
- tests/imports.rs
- E2E Testing Patterns
- AccountPage.vue
- tests/invites.rs
- docs/README.md
- Documentation Governance Router
- Test Collaboration Governance
- Documentation Governance Router
- Test Collaboration Governance
- sync
- vault.rs
- listening/daily.rs
- Documentation Lookup (Context7)
- Verification Loop Skill
- collection_files.rs
- server/src/main.rs
- deserialize
- conflicts/rename.rs
- duration
- seeds.rs
- password_change.rs
- Documentation Lookup (Context7)
- Verification Loop Skill
- api-client/package.json
- Change Impact Analysis
- Module Governance
- Module Regression Ledger
- Product Capability
- Unified Memory
- list_history
- listening_recent.rs
- Change Impact Analysis
- Module Governance
- Module Regression Ledger
- Product Capability
- Unified Memory
- rules
- TESTS.md — Test Assets and Required Test Points
- ROADMAP.md
- OfflineGrant
- radio/handlers.rs
- TESTS.md — Test Assets and Required Test Points
- checks.yml
- BUSINESS_RULES.md
- compilerOptions
- server/src/lib.rs
- ensure_runs
- header
- ContextKind
- Kind
- list
- list_recent
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- interface
- OBSERVATIONS.md
- interface
- resolve_track
- interface
- Status
- Ход реализации
- schema.d.ts
- REGRESSION.md — Module Regression Ledger
- TrackEvent
- REGRESSION.md — Module Regression Ledger
- job_status
- meowwave-client
- meowwave-server
- daily_slot
- ImportSource
- tests/fixtures.rs
- AudioError
- Kind
- ConfigError
- scheduler/mod.rs
- PlaylistRemovalConflicts.vue
- PlaylistRenameConflicts.vue
- usePlaybackQueue.ts
- bootstrap_admin
- scripts
- auth.test.ts
- scheduler/aggregate.rs

## God Nodes (most connected - your core abstractions)
1. `AuthFailure` - 256 edges
2. `AuthError` - 168 edges
3. `local_peer()` - 90 edges
4. `AuthClient` - 81 edges
5. `now_ms()` - 77 edges
6. `open_database()` - 64 edges
7. `require_active()` - 60 edges
8. `auth_router()` - 55 edges
9. `AuthState` - 53 edges
10. `setup()` - 49 edges

## Surprising Connections (you probably didn't know these)
- `API MeowWave` --references--> `Artist`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/catalog.ts
- `API MeowWave` --references--> `Playlist`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/playlists.ts
- `API MeowWave` --references--> `PlaylistItem`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/playlists.ts
- `check_spine_paths()` --calls--> `without_fenced_code()`  [EXTRACTED]
  .agents/skills/docs-governance/scripts/audit-docs.py → .claude/skills/docs-governance/scripts/markdown_links.py
- `main()` --calls--> `check_modules()`  [EXTRACTED]
  .agents/skills/docs-governance/scripts/audit-docs.py → .claude/skills/docs-governance/scripts/module_audit.py

## Import Cycles
- 1-file cycle: `apps/server/src/recommendations/pipeline.rs -> apps/server/src/recommendations/pipeline.rs`
- 1-file cycle: `apps/client/src-tauri/src/auth.rs -> apps/client/src-tauri/src/auth.rs`
- 2-file cycle: `apps/server/src/recommendations/collections/handlers.rs -> apps/server/src/recommendations/collections/mod.rs -> apps/server/src/recommendations/collections/handlers.rs`
- 2-file cycle: `apps/server/src/recommendations/collections/handlers.rs -> apps/server/src/recommendations/mod.rs -> apps/server/src/recommendations/collections/handlers.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/password.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/preferences.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/session.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth.rs -> apps/server/src/auth/session.rs -> apps/server/src/auth.rs`
- 2-file cycle: `apps/server/src/auth.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth.rs`
- 2-file cycle: `apps/server/src/recommendations/mod.rs -> apps/server/src/recommendations/radio/handlers.rs -> apps/server/src/recommendations/mod.rs`
- 2-file cycle: `apps/server/src/recommendations/mod.rs -> apps/server/src/recommendations/streams/next.rs -> apps/server/src/recommendations/mod.rs`
- 2-file cycle: `apps/server/src/recommendations/mod.rs -> apps/server/src/recommendations/streams/start.rs -> apps/server/src/recommendations/mod.rs`
- 2-file cycle: `apps/server/src/auth/admin_backups.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_backups.rs`
- 2-file cycle: `apps/server/src/sync/listening.rs -> apps/server/src/sync/listening/daily.rs -> apps/server/src/sync/listening.rs`
- 2-file cycle: `apps/server/src/sync/listening.rs -> apps/server/src/sync/listening/history.rs -> apps/server/src/sync/listening.rs`
- 2-file cycle: `apps/server/src/sync/listening.rs -> apps/server/src/sync/listening/projection.rs -> apps/server/src/sync/listening.rs`
- 2-file cycle: `apps/server/src/sync/listening.rs -> apps/server/src/sync/listening/stats.rs -> apps/server/src/sync/listening.rs`
- 2-file cycle: `apps/server/src/auth/admin.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin.rs`
- 2-file cycle: `apps/server/src/auth/admin_jobs.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_jobs.rs`
- 2-file cycle: `apps/server/src/auth/invites.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/invites.rs`

## Communities (213 total, 13 thin omitted)

### Community 0 - "json"
Cohesion: 0.05
Nodes (111): auth_router(), change_password(), PasswordChange, RecentEntity, event(), availability_reports_are_private_device_scoped_and_retry_safe(), availability_snapshot_recovers_each_device_and_resumes_ordered_pull(), publishes_metadata_once_and_keeps_conflicting_versions_separate() (+103 more)

### Community 1 - "scheduler/queue.rs"
Cohesion: 0.13
Nodes (19): process(), BACKUP_ERROR, backup_file(), fail(), MAX_ATTEMPTS, process(), claim(), claim_global() (+11 more)

### Community 2 - "client/package.json"
Cohesion: 0.07
Nodes (38): devDependencies, @antfu/eslint-config@7.7.3, eslint@^10.16.0, jsdom@^29.0.0, sass@^1.108.2, stylelint@^18.2.0, stylelint-config-recommended-vue@^2.0.0, stylelint-config-standard-scss@^18.0.0 (+30 more)

### Community 3 - "i18n/index.ts"
Cohesion: 0.06
Nodes (21): @lucide/vue@^1.87.0, reportState, { t, locale }, versions, confirmation, invite, password, registering (+13 more)

### Community 4 - "sync_snapshot.rs"
Cohesion: 0.08
Nodes (42): server_url(), recent_and_liked_recordings_use_the_verified_local_snapshot(), link_survives_restart_and_is_private_to_the_offline_profile(), signed_grant(), cached_pages_preserve_positions_and_require_a_verified_profile(), invalid_receipt_rolls_back_the_batch(), conflict_confirmation_checks_the_reviewed_revision_and_replaces_the_key(), reviews_playlist_deletion_against_the_current_cached_revision() (+34 more)

### Community 5 - "AuthClient"
Cohesion: 0.08
Nodes (47): AuthClient, AccountDevices, auth_devices(), auth_revoke_device(), Device, DevicePage, can_fallback(), decode() (+39 more)

### Community 6 - "outbox/mod.rs"
Cohesion: 0.07
Nodes (33): acknowledge(), acknowledge_listening(), prune_confirmed(), encode_batch(), BATCH_LIMIT, BatchReply, ItemEdit, Insert (+25 more)

### Community 7 - "src-tauri/src/auth.rs"
Cohesion: 0.08
Nodes (30): allows_https_and_only_literal_loopback_for_http(), endpoint(), valid_token(), auth_connect(), auth_logout(), auth_profile(), clear(), ConnectInput (+22 more)

### Community 8 - "platform/index.ts"
Cohesion: 0.06
Nodes (49): conflicts, emit, failed, load(), props, resolve(), resolving, { t } (+41 more)

### Community 9 - "taste.rs"
Cohesion: 0.10
Nodes (41): build_horizon(), calculate(), CONFIG_VERSION, DailySignal, DAY_MS, fresh_snapshot(), get_profile(), Horizon (+33 more)

### Community 10 - "App.vue"
Cohesion: 0.07
Nodes (29): libraryRevision, { locale, t }, nativeApp, navigate(), readSection(), section, session, syncSection() (+21 more)

### Community 11 - "admin.rs"
Cohesion: 0.16
Nodes (25): AccountStatus, Active, Blocked, AccountUpdate, create_user(), CREDENTIAL_WINDOW_MS, decode_cursor(), DeviceRow (+17 more)

### Community 12 - "Security Checklist"
Cohesion: 0.04
Nodes (48): 10. Dependency Security, 1. Secrets Management, 2. Input Validation, 3. SQL Injection Prevention, 4. Authentication & Authorization, 5. XSS Prevention, 6. CSRF Protection, 7. Rate Limiting (+40 more)

### Community 13 - "Security Checklist"
Cohesion: 0.04
Nodes (48): 10. Dependency Security, 1. Secrets Management, 2. Input Validation, 3. SQL Injection Prevention, 4. Authentication & Authorization, 5. XSS Prevention, 6. CSRF Protection, 7. Rate Limiting (+40 more)

### Community 14 - "parsers.ts"
Cohesion: 0.11
Nodes (37): matchKey(), normalizeText(), baseName(), CSV_HEADER_ALIASES, decodeCollectionText(), detectFormat(), isAbsoluteLocation(), JsonRecordShape (+29 more)

### Community 15 - "WorkspacePage.vue"
Cohesion: 0.06
Nodes (33): WorkspaceSection, useCatalog(), load(), show(), toggleLike(), { account, session, section, updateLibrary, libraryRevision }, addError, adding (+25 more)

### Community 16 - "Test-Driven Development Workflow"
Cohesion: 0.04
Nodes (45): 1. Tests BEFORE Code, 2. Coverage Requirements, 3. Test Types, API Integration Test Pattern, Best Practices, Bun Native Test Pattern (`bun:test`), CI/CD Integration, Common Testing Mistakes to Avoid (+37 more)

### Community 17 - "Test-Driven Development Workflow"
Cohesion: 0.04
Nodes (45): 1. Tests BEFORE Code, 2. Coverage Requirements, 3. Test Types, API Integration Test Pattern, Best Practices, Bun Native Test Pattern (`bun:test`), CI/CD Integration, Common Testing Mistakes to Avoid (+37 more)

### Community 18 - "auth/login.rs"
Cohesion: 0.10
Nodes (11): ACCESS_TTL_MS, Account, AuthState, Device, Login, login(), Platform, Android (+3 more)

### Community 19 - ".agents/skills/docs-governance/scripts/audit-docs.py"
Cohesion: 0.14
Nodes (32): adr_identifier(), apply_custom_roles(), check_adr(), check_adr_lifecycle(), check_artifacts(), check_context(), check_derived_history_index(), check_log() (+24 more)

### Community 20 - "src/imports.rs"
Cohesion: 0.10
Nodes (34): analyze(), applied_snapshot(), confirm(), ConfirmInput, ConfirmResult, Counts, create_preview(), expire() (+26 more)

### Community 21 - "AuthError"
Cohesion: 0.09
Nodes (38): AuthError, AuthAlreadyConnected, AuthForbidden, AuthInvalidCredentials, AuthSessionExpired, AuthUsernameTaken, CollectionDialogUnavailable, CollectionFileTooLarge (+30 more)

### Community 22 - "local_peer"
Cohesion: 0.11
Nodes (26): create_job(), get_schedule(), hhmm(), JOB_COLUMNS, job_json(), job_json_by_id(), JOB_STATUSES, JobInput (+18 more)

### Community 23 - "Coding Standards & Best Practices"
Cohesion: 0.05
Nodes (41): 1. Long Functions, 1. Readability First, 2. Deep Nesting, 2. KISS (Keep It Simple, Stupid), 3. DRY (Don't Repeat Yourself), 3. Magic Numbers, 4. YAGNI (You Aren't Gonna Need It), API Design Standards (+33 more)

### Community 24 - "Path"
Cohesion: 0.19
Nodes (33): apply_custom_roles(), check_adr(), check_artifacts(), check_context(), check_derived_history_index(), check_log(), check_markdown_links(), check_orphans() (+25 more)

### Community 25 - "Coding Standards & Best Practices"
Cohesion: 0.05
Nodes (41): 1. Long Functions, 1. Readability First, 2. Deep Nesting, 2. KISS (Keep It Simple, Stupid), 3. DRY (Don't Repeat Yourself), 3. Magic Numbers, 4. YAGNI (You Aren't Gonna Need It), API Design Standards (+33 more)

### Community 26 - "API Design Patterns"
Cohesion: 0.05
Nodes (38): API Design Checklist, API Design Patterns, Authentication and Authorization, Authorization Patterns, Collection Response (with Pagination), Common Mistakes, Cursor-Based (Scalable), Error Response (+30 more)

### Community 27 - "re"
Cohesion: 0.10
Nodes (29): check_markdown_links(), indexed_adr_paths(), plausible_code_path(), plausible_deletion_path(), resolve_target(), _html_comment_end(), inline_link_targets(), _is_escaped() (+21 more)

### Community 28 - "scheduler/embedding.rs"
Cohesion: 0.17
Nodes (16): ServerConfig, AnalysisError, EmptyAudio, MemoryExceeded, NonFinite, ZeroNorm, AudioAnalyzer, check_memory_limit() (+8 more)

### Community 29 - "API Design Patterns"
Cohesion: 0.05
Nodes (38): API Design Checklist, API Design Patterns, Authentication and Authorization, Authorization Patterns, Collection Response (with Pagination), Common Mistakes, Cursor-Based (Scalable), Error Response (+30 more)

### Community 30 - "push.rs"
Cohesion: 0.16
Nodes (23): ActiveAccount, apply_delete(), apply(), apply_availability_operation(), apply_create_operation(), apply_delete_operation(), apply_like_operation(), apply_listening_operation() (+15 more)

### Community 31 - "PlaylistTracks.vue"
Cohesion: 0.06
Nodes (42): cached, changesPending, cursor, deleteCard, deleteForm, deleteTrigger, description, edit() (+34 more)

### Community 32 - "catalog_embeddings.rs"
Cohesion: 0.16
Nodes (31): AURORA, author_id(), CANDIDATE_MODEL_ID, COMET, COMET_DUP, component(), contributor(), DISABLED_MODEL_ID (+23 more)

### Community 33 - "AuthFailure"
Cohesion: 0.06
Nodes (35): AuthFailure, ArtistNotFound, BackupNotFound, BackupNotRestorable, Conflict, Credentials, CredentialsIssued, CursorExpired (+27 more)

### Community 34 - "config.rs"
Cohesion: 0.13
Nodes (24): publish_daily(), DAILY_FAMILIAR, DAILY_FAMILIAR_PCT, DAILY_FRESH, PER_ARTIST, PER_ARTIST_RELAX, PER_RELEASE, PER_WORK (+16 more)

### Community 35 - "collections/handlers.rs"
Cohesion: 0.19
Nodes (6): CollectionRow, list_collection_items(), list_collections(), Recommendations, router(), CollectionPage

### Community 36 - "src/catalog.rs"
Cohesion: 0.11
Nodes (16): Artist, EMBEDDING_BODY_LIMIT, EMBEDDING_WINDOW, EMBEDDING_WRITES_PER_WINDOW, get_recording(), list_recordings(), ListQuery, track_select! (+8 more)

### Community 37 - "src/playlists.rs"
Cohesion: 0.16
Nodes (16): apply_create(), apply_edit(), create(), get_playlist(), Library, list(), ListQuery, Page (+8 more)

### Community 38 - "LibraryPanel.vue"
Cohesion: 0.11
Nodes (19): usePlaylists(), create(), load(), remove(), send(), createPlaylist(), deletePlaylist(), readPlaylists() (+11 more)

### Community 39 - "api.rs"
Cohesion: 0.16
Nodes (11): bounded_body(), client(), RESPONSE_LIMIT, retry_after(), send(), send_empty(), send_json(), send_json_bounded() (+3 more)

### Community 40 - "auth/catalog.rs"
Cohesion: 0.13
Nodes (26): Artist, attach_local_info(), cached_recordings(), catalog_page(), CATALOG_RESPONSE_LIMIT, CatalogEntry, Artist, Recording (+18 more)

### Community 41 - "sync/snapshots.rs"
Cohesion: 0.10
Nodes (15): SELECT_TRACK, SELECT_PLAYLIST, collect(), create(), Entry, INSERT_BATCH, LIFETIME_MS, MAX_ACTIVE (+7 more)

### Community 42 - "pipeline.rs"
Cohesion: 0.10
Nodes (25): publish_thematic(), ARTIST_POOL_LIMIT, CHUNK, CONFIG_VERSION, DAILY_MINIMUM, DAILY_TARGET, DAY_MS, EMBEDDING_BLOCK (+17 more)

### Community 43 - "sync.rs"
Cohesion: 0.11
Nodes (13): Change, Cursor, Page, page_limit(), PageQuery, Payload, pull(), pull_context() (+5 more)

### Community 44 - "windows.rs"
Cohesion: 0.07
Nodes (4): open(), pick_file(), select_file(), TICKS_PER_MS

### Community 45 - "registration.rs"
Cohesion: 0.12
Nodes (15): bootstrap_admin(), BootstrapError, AlreadyInitialized, Clock, InvalidPassword, InvalidUsername, PasswordHash, Storage (+7 more)

### Community 46 - "auth/admin_backups.rs"
Cohesion: 0.15
Nodes (20): audit(), BACKUP_COLUMNS, backup_filename(), backup_json(), BackupRow, backups_dir(), BackupsQuery, commit_restore() (+12 more)

### Community 47 - "open_database"
Cohesion: 0.18
Nodes (15): main(), MIGRATIONS, open_database(), sqlite_options(), availability_scope_migration_preserves_like_snapshots(), catalog_migration_rolls_back_on_conflict_and_preserves_existing_accounts(), embedding_registry_migration_enforces_versioned_vector_cache(), failed_migration_does_not_leave_partially_applied_accounts_schema() (+7 more)

### Community 48 - "journal.rs"
Cohesion: 0.16
Nodes (15): a_failed_write_retries_the_same_checkpoint(), add_range(), Attempt, CHECKPOINT, Context, counts_audible_time_and_merges_replayed_ranges(), Event, Journal (+7 more)

### Community 49 - "conflicts/creation.rs"
Cohesion: 0.29
Nodes (9): CreationConflict, CreationResolution, Discard, Retry, playlist_creation_conflicts(), read_creation_conflicts(), resolve_creation(), resolve_playlist_creation() (+1 more)

### Community 50 - "list"
Cohesion: 0.12
Nodes (15): Action, Insert, Move, Remove, apply(), apply_item(), available_key(), GAP (+7 more)

### Community 51 - ".agents/skills/docs-governance/scripts/module_audit.py"
Cohesion: 0.11
Nodes (8): AuditReport, carrier_candidates(), check_modules(), LinkChecker, AuditReport, carrier_candidates(), check_modules(), LinkChecker

### Community 52 - "now_ms"
Cohesion: 0.16
Nodes (12): Device, DeviceQuery, DeviceRow, list_devices(), revoke_device(), now_ms(), authenticate(), bearer_token() (+4 more)

### Community 53 - "auth/preferences.rs"
Cohesion: 0.14
Nodes (15): apply(), get(), HistoryVisibility, Private, load(), Outcome, Applied, Conflict (+7 more)

### Community 54 - "embeddings.rs"
Cohesion: 0.14
Nodes (16): accepts_only_lowercase_hex_digests(), applied(), digest_matches_sha256_hex(), EmbeddingInput, EmbeddingWrite, input(), input_validation_covers_vector_bounds_and_provenance(), normalized_vector() (+8 more)

### Community 55 - "AudioError"
Cohesion: 0.18
Nodes (6): Engine, playback(), Control, stopping_invalidates_a_file_picker_completion(), Track, winrt_plays_pauses_and_seeks_a_local_wav()

### Community 56 - "search.rs"
Cohesion: 0.11
Nodes (15): SELECT_RELEASE, fts_query(), Hit, load_items(), search_catalog(), SearchItem, Artist, Recording (+7 more)

### Community 57 - "require_active"
Cohesion: 0.21
Nodes (15): require_active(), Catalog, decode_cursor(), encode_cursor(), get_artist(), get_release(), list_artist_releases(), list_release_recordings() (+7 more)

### Community 58 - "seal"
Cohesion: 0.13
Nodes (9): create_invite(), created(), MAX_TTL_SECONDS, NewInvite, Receipt, RETRY_WINDOW_MS, fresh_token(), open() (+1 more)

### Community 59 - "DATABASE_SERVER.md"
Cohesion: 0.10
Nodes (14): MeowWave Server, Запуск серверного прототипа, Первый администратор, Проба SQLite, Пользователи и авторизация MeowWave, Локальная база MeowWave, Центральная база данных MeowWave, Развёртывание MeowWave (+6 more)

### Community 60 - "collection.rs"
Cohesion: 0.27
Nodes (11): Collections, list(), list_albums(), list_followed(), PageQuery, response(), router(), set() (+3 more)

### Community 61 - "catalog_releases.rs"
Cohesion: 0.18
Nodes (18): ARTIST_A, artist_and_release_details_follow_the_published_contract(), ARTIST_B, artist_releases_and_release_recordings_walk_keyset_pages(), cursors_never_cross_entities_or_users(), GROUP_ONE, ids(), login() (+10 more)

### Community 62 - "start_stream"
Cohesion: 0.17
Nodes (4): recently_heard(), soft_candidates(), rebuild_daily_carousels(), start_stream()

### Community 63 - "proposals.rs"
Cohesion: 0.16
Nodes (10): created(), ExternalIds, insert_recording(), MetadataProposal, propose_recording(), Provenance, EmbeddedTags, Manual (+2 more)

### Community 64 - "set"
Cohesion: 0.10
Nodes (16): apply_like(), LikeOutcome, Applied, Conflict, Duplicate, LikeRow, LikeState, list() (+8 more)

### Community 65 - "admin_accounts.rs"
Cohesion: 0.33
Nodes (16): activate(), admin_creates_an_account_with_a_single_use_temporary_password(), admin_lists_and_revokes_devices_of_any_account(), admin_pages_are_sealed_per_administrator(), admin_resets_passwords_and_revokes_every_session(), admin_routes_reject_anonymous_callers_and_plain_users(), admin_updates_roles_and_status_with_version_checks(), call() (+8 more)

### Community 66 - "Machine Learning Engineering Workflow"
Cohesion: 0.09
Nodes (22): 1. Define the Prediction Contract, 2. Lock the Data Contract, 3. Build a Reproducible Pipeline, 4. Evaluate Before Promotion, 5. Package for Serving, 6. Operate the Model, Anti-Patterns, Core Workflow (+14 more)

### Community 67 - "AccountDevices.vue"
Cohesion: 0.14
Nodes (15): currentId, cursor, dateFormat, devices, emit, loadDevices(), loadFailed, loading (+7 more)

### Community 68 - "vue-i18n"
Cohesion: 0.08
Nodes (21): dependencies, @fontsource-variable/literata@^5.3.0, @fontsource-variable/manrope@^5.3.0, @fontsource-variable/roboto-condensed@^5.3.0, @meowwave/api-client@file:../../packages/api-client, @tauri-apps/api@^2.0.0, vue@^3.5.0, vue-i18n@^11.0.0 (+13 more)

### Community 69 - "outbox/tests/mod.rs"
Cohesion: 0.33
Nodes (6): playlist_removal_conflicts(), read_conflicts(), RemovalConflict, resolve(), resolve_playlist_removal(), replay_blocks_later_edits_until_an_insertion_conflict_is_cancelled()

### Community 70 - "stats.rs"
Cohesion: 0.13
Nodes (11): day_label(), counts_only_the_parts_of_intervals_inside_the_rolling_window(), Cursor, Dimension, Artist, Context, Recording, list_stats() (+3 more)

### Community 71 - "Machine Learning Engineering Workflow"
Cohesion: 0.09
Nodes (22): 1. Define the Prediction Contract, 2. Lock the Data Contract, 3. Build a Reproducible Pipeline, 4. Evaluate Before Promotion, 5. Package for Serving, 6. Operate the Model, Anti-Patterns, Core Workflow (+14 more)

### Community 72 - "sync/availability.rs"
Cohesion: 0.22
Nodes (14): iso_time(), apply(), Availability, FileState, Available, Missing, Removed, Outcome (+6 more)

### Community 73 - "TRACEABILITY.md"
Cohesion: 0.11
Nodes (10): Архитектура MeowWave, Микс дня MeowWave, Frontend-архитектура MeowWave, Статистика прослушиваний MeowWave, Структура репозитория MeowWave, Общий клиент MeowWave, Локальное хранение и очистка MeowWave, Технологический стек MeowWave (+2 more)

### Community 74 - "me_collections.rs"
Cohesion: 0.23
Nodes (15): ARTIST_A, GROUP_ONE, GROUP_SINGLE, GROUP_THREE, GROUP_TWO, login(), PASSWORD, protected() (+7 more)

### Community 75 - "DECISIONS.md"
Cohesion: 0.11
Nodes (11): Администрирование MeowWave, Архитектурные решения MeowWave, Моя волна MeowWave, MeowWave, Радиостанции MeowWave, Рекомендательная система MeowWave, Требования MeowWave, Музыкальный профиль MeowWave (+3 more)

### Community 76 - "Domain Context and Decision Handoff"
Cohesion: 0.10
Nodes (18): Source and adaptation, ADR Handoff: Reuse the Existing Capability, Anti-Patterns, Attribution, Domain Context and Decision Handoff, Domain Context Artifact: Domain Language Only, Examples, How It Works (+10 more)

### Community 77 - "vue"
Cohesion: 0.32
Nodes (10): failure(), retryable, useLibrarySync(), cancelTimer(), onVisibilityChange(), schedule(), update(), wake() (+2 more)

### Community 78 - "Action"
Cohesion: 0.11
Nodes (18): Action, Pause, Play, Seek, Snapshot, Stop, Volume, audio_control() (+10 more)

### Community 79 - "convergence.rs"
Cohesion: 0.10
Nodes (6): event_pending(), playlist_page(), seed_event(), get(), readiness_requires_sqlite_while_liveness_only_requires_the_process(), PASSWORD

### Community 80 - "Pool"
Cohesion: 0.23
Nodes (10): Boost, Candidate, diversify(), empty_pool(), make_candidate(), Pool, score_changes_predictably_with_vector(), score_cmp() (+2 more)

### Community 81 - "restore.rs"
Cohesion: 0.23
Nodes (19): apply_pending_restore(), audit_restore(), backups_dir(), Candidate, guard_snapshot(), GuardRow, inspect_file(), mark_job() (+11 more)

### Community 82 - "listening.rs"
Cohesion: 0.17
Nodes (9): apply(), CLOCK_TOLERANCE_MS, Context, Event, MAX_MS, apply(), backfill_playback_attempts(), LegacyEvent (+1 more)

### Community 83 - "Domain Context and Decision Handoff"
Cohesion: 0.10
Nodes (18): Source and adaptation, ADR Handoff: Reuse the Existing Capability, Anti-Patterns, Attribution, Domain Context and Decision Handoff, Domain Context Artifact: Domain Language Only, Examples, How It Works (+10 more)

### Community 84 - "steps"
Cohesion: 0.11
Nodes (21): runs-on, steps, timeout-minutes, RUSTUP_TOOLCHAIN, jobs, client, server, os (+13 more)

### Community 85 - "offline.rs"
Cohesion: 0.16
Nodes (8): Claims, Grant, Grant<'a>, Header, Key, MAX_GRANT_BYTES, MAX_LIFETIME, OfflineAccess

### Community 86 - "tauri.conf.json"
Cohesion: 0.10
Nodes (19): minSdkVersion, app, security, windows, build, beforeBuildCommand, beforeDevCommand, devUrl (+11 more)

### Community 87 - "auth/refresh.rs"
Cohesion: 0.14
Nodes (12): AccountRow, IssuedSession, token_hash(), valid_token(), clear_response(), Current, Receipt, Refresh (+4 more)

### Community 88 - "path"
Cohesion: 0.27
Nodes (4): account_device(), installation_id(), installation_survives_reopen_and_device_is_scoped_to_account_and_server(), read_id()

### Community 89 - "tests/admin_backups.rs"
Cohesion: 0.31
Nodes (12): backup_routes_reject_anonymous_callers_and_plain_users(), call_key(), create_backup_queues_worker_job_and_replays_same_key(), create_user(), finish_backup(), list_backups_pages_and_rejects_bad_queries(), login(), owner_token() (+4 more)

### Community 90 - "tests/admin_jobs.rs"
Cohesion: 0.33
Nodes (12): call_key(), create_user(), enqueue_coalesces_by_kind_scope_and_slot(), enqueue_replay_and_validation(), job_routes_reject_anonymous_callers_and_plain_users(), list_filters_pages_and_rejects_bad_queries(), login(), owner_token() (+4 more)

### Community 91 - "restore_apply.rs"
Cohesion: 0.26
Nodes (12): call_key(), committed_plan(), committed_restore_is_applied_on_restart_and_rotates_epoch(), create_user(), finish_backup(), login(), owner_token(), PASSWORD (+4 more)

### Community 92 - "REPORT.md"
Cohesion: 0.11
Nodes (12): Загрузки MeowWave, Импорт коллекций MeowWave, Тексты песен MeowWave, Музыкальные источники MeowWave, Открытые вопросы MeowWave, Технические задачи аудиоэмбеддингов (не блокируют реализацию), Технические задачи удалённого доступа (не блокируют разработку бэкенда), Технические задачи условий внешних API (не блокируют реализацию) (+4 more)

### Community 93 - "E2E Testing Patterns"
Cohesion: 0.11
Nodes (17): Artifact Management, CI/CD Integration, Common Causes & Fixes, E2E Testing Patterns, Financial / Critical Flow Testing, Flaky Test Patterns, Identify Flakiness, Page Object Model (POM) (+9 more)

### Community 94 - "AudioService"
Cohesion: 0.16
Nodes (11): Job, JobRequest, Audio, BeginPick, missing_linked_file_is_reported_by_the_native_engine(), Reply, Generation, Snapshot (+3 more)

### Community 95 - "apply"
Cohesion: 0.16
Nodes (10): apply(), Collection, Album, Artist, SavedOutcome, Applied, Conflict, Duplicate (+2 more)

### Community 96 - "next.rs"
Cohesion: 0.22
Nodes (6): StreamNext, batch_state(), familiar_quota(), next_batch(), find_stream_receipt(), persist_batch()

### Community 97 - "tests/imports.rs"
Cohesion: 0.33
Nodes (12): expired_previews_are_rejected_and_previews_are_isolated_by_owner(), get_json(), import_preview_matches_confirm_and_replays_idempotently(), login(), PASSWORD, post_json(), preview_body(), preview_validation_and_unknown_recording_resolution_fail() (+4 more)

### Community 98 - "E2E Testing Patterns"
Cohesion: 0.11
Nodes (17): Artifact Management, CI/CD Integration, Common Causes & Fixes, E2E Testing Patterns, Financial / Critical Flow Testing, Flaky Test Patterns, Identify Flakiness, Page Object Model (POM) (+9 more)

### Community 99 - "AccountPage.vue"
Cohesion: 0.09
Nodes (24): updateLibrary, AccountSession, errors, useAccountSession(), connect(), loadProfile(), logout(), showError() (+16 more)

### Community 100 - "tests/invites.rs"
Cohesion: 0.35
Nodes (11): a_registration_conflict_preserves_the_invite_and_creates_no_partial_account(), administrator_issues_an_invite_once_and_can_retry_with_the_same_key(), concurrent_registration_consumes_the_invite_once(), expired_and_revoked_invites_do_not_create_accounts(), invite_issuance_requires_an_active_administrator(), issue(), PASSWORD, password_login() (+3 more)

### Community 101 - "docs/README.md"
Cohesion: 0.13
Nodes (9): Аудиодвижок MeowWave, MeowWave Desktop, Музыкальные метаданные MeowWave, Документация MeowWave, Социальные возможности MeowWave, Десктопный интерфейс MeowWave, Дизайн MeowWave, Темы по референсам (+1 more)

### Community 102 - "Documentation Governance Router"
Cohesion: 0.12
Nodes (14): Audit Contract, Documentation Artifact-Role Contract, Mapping File, Progressive Adoption, Role Registry, Boundaries, Documentation Governance Router, Examples (+6 more)

### Community 103 - "Test Collaboration Governance"
Cohesion: 0.12
Nodes (15): 1. Inventory Existing Test Assets, 2. Convert Requirements, Rules, and Risks into TEST-IDs, 3. Convert Bugs into Regression Protection, 4. Drive Cross-Boundary Tests from One Contract, 5. Review Test Evidence, Anti-Patterns, Goal, Output (+7 more)

### Community 104 - "Documentation Governance Router"
Cohesion: 0.12
Nodes (14): Audit Contract, Documentation Artifact-Role Contract, Mapping File, Progressive Adoption, Role Registry, Boundaries, Documentation Governance Router, Examples (+6 more)

### Community 105 - "Test Collaboration Governance"
Cohesion: 0.12
Nodes (15): 1. Inventory Existing Test Assets, 2. Convert Requirements, Rules, and Risks into TEST-IDs, 3. Convert Bugs into Regression Protection, 4. Drive Cross-Boundary Tests from One Contract, 5. Review Test Evidence, Anti-Patterns, Goal, Output (+7 more)

### Community 106 - "sync"
Cohesion: 0.25
Nodes (7): apply(), Change, Page, storage_error(), sync(), Update, valid_cursor()

### Community 107 - "vault.rs"
Cohesion: 0.16
Nodes (6): clear(), crypt(), FILE, LIMIT, Output, save()

### Community 108 - "listening/daily.rs"
Cohesion: 0.34
Nodes (12): adjust_counts(), adjust_day(), apply(), attempt_counts(), AttemptKey, backfill_listening_daily(), Counts, DAY_MS (+4 more)

### Community 109 - "Documentation Lookup (Context7)"
Cohesion: 0.14
Nodes (13): Best Practices, Core Concepts, Documentation Lookup (Context7), Example: Next.js middleware, Example: Prisma query, Example: Supabase auth methods, Examples, How it works (+5 more)

### Community 110 - "Verification Loop Skill"
Cohesion: 0.14
Nodes (13): Continuous Mode, Integration with Hooks, Output Format, Phase 1: Build Verification, Phase 2: Type Check, Phase 3: Lint Check, Phase 4: Test Suite, Phase 5: Security Scan (+5 more)

### Community 111 - "collection_files.rs"
Cohesion: 0.24
Nodes (8): collection_file_pick(), MAX_COLLECTION_BYTES, pick_and_read(), pick_file(), PickedCollectionFile, read_capped(), read_capped_accepts_small_files_and_reports_name(), read_capped_rejects_oversized_files()

### Community 112 - "server/src/main.rs"
Cohesion: 0.19
Nodes (4): create_initial_admin(), main(), serve(), shutdown_signal()

### Community 113 - "deserialize"
Cohesion: 0.11
Nodes (13): enqueue(), FileState, Available, Missing, Removed, Report, native_runtime(), RuntimeInfo (+5 more)

### Community 114 - "conflicts/rename.rs"
Cohesion: 0.29
Nodes (9): playlist_rename_conflicts(), read_rename_conflicts(), RenameConflict, RenameResolution, Discard, Retry, resolve_playlist_rename(), resolve_rename() (+1 more)

### Community 115 - "duration"
Cohesion: 0.21
Nodes (5): Bucket, Limiter, Limiter<K>, LoginAttempts, MAX_BUCKETS

### Community 116 - "seeds.rs"
Cohesion: 0.13
Nodes (16): RADIO_SEEDS_PER_KIND, SEED_HALF_LIFE_DAYS, SEED_LONG_DAYS, SEED_RECENT_DAYS, SeedKind, Artist, Recording, days_from_date() (+8 more)

### Community 117 - "password_change.rs"
Cohesion: 0.32
Nodes (7): call(), login(), must_change_password_status_limits_access_and_clears_after_the_change(), owner_changes_the_password_after_checking_the_current_one(), PASSWORD, REPLACEMENT, setup()

### Community 118 - "Documentation Lookup (Context7)"
Cohesion: 0.14
Nodes (13): Best Practices, Core Concepts, Documentation Lookup (Context7), Example: Next.js middleware, Example: Prisma query, Example: Supabase auth methods, Examples, How it works (+5 more)

### Community 119 - "Verification Loop Skill"
Cohesion: 0.14
Nodes (13): Continuous Mode, Integration with Hooks, Output Format, Phase 1: Build Verification, Phase 2: Type Check, Phase 3: Lint Check, Phase 4: Test Suite, Phase 5: Security Scan (+5 more)

### Community 120 - "api-client/package.json"
Cohesion: 0.16
Nodes (13): devDependencies, openapi-typescript@^7.0.0, typescript@~5.9.0, typescript, name, private, scripts, check (+5 more)

### Community 121 - "Change Impact Analysis"
Cohesion: 0.15
Nodes (12): Anti-Patterns, Before the Change, Change Impact Analysis, Examples, How It Works, Output, Post-Implementation Alignment, Related Skills (+4 more)

### Community 122 - "Module Governance"
Cohesion: 0.15
Nodes (12): 1. Discover the boundary before creating documents, 2. Separate project-wide rules from local rules, 3. Reuse the existing knowledge owners, 4. Maintain only the authorized records, 5. Verify both meaning and links, Anti-Patterns, Delivery, Examples (+4 more)

### Community 123 - "Module Regression Ledger"
Cohesion: 0.15
Nodes (12): Anti-Patterns, Audit Flow, Boundary with Adjacent Methods, Connection to TESTS.md, Four Invariants, Ledger Discipline, Module Regression Ledger, Problem (+4 more)

### Community 124 - "Product Capability"
Cohesion: 0.15
Nodes (12): 1. Restate the capability, 2. Resolve capability constraints, 3. Define the implementation-facing contract, 4. Translate into execution, Canonical Artifact, Core Workflow, Good Outcomes, Inputs (+4 more)

### Community 125 - "Unified Memory"
Cohesion: 0.15
Nodes (12): 1. Recall before writing, 2. Save context, 3. Hand off work, 4. Validate the vault, MCP Setup, Recall is evidence, not certainty, Runtime Prerequisite, Trust And Data Boundaries (+4 more)

### Community 127 - "listening_recent.rs"
Cohesion: 0.37
Nodes (6): login(), PASSWORD, protected(), recent_entities_group_playback_contexts_and_page_by_recency(), setup(), sync_push()

### Community 128 - "Change Impact Analysis"
Cohesion: 0.15
Nodes (12): Anti-Patterns, Before the Change, Change Impact Analysis, Examples, How It Works, Output, Post-Implementation Alignment, Related Skills (+4 more)

### Community 129 - "Module Governance"
Cohesion: 0.15
Nodes (12): 1. Discover the boundary before creating documents, 2. Separate project-wide rules from local rules, 3. Reuse the existing knowledge owners, 4. Maintain only the authorized records, 5. Verify both meaning and links, Anti-Patterns, Delivery, Examples (+4 more)

### Community 130 - "Module Regression Ledger"
Cohesion: 0.15
Nodes (12): Anti-Patterns, Audit Flow, Boundary with Adjacent Methods, Connection to TESTS.md, Four Invariants, Ledger Discipline, Module Regression Ledger, Problem (+4 more)

### Community 131 - "Product Capability"
Cohesion: 0.15
Nodes (12): 1. Restate the capability, 2. Resolve capability constraints, 3. Define the implementation-facing contract, 4. Translate into execution, Canonical Artifact, Core Workflow, Good Outcomes, Inputs (+4 more)

### Community 132 - "Unified Memory"
Cohesion: 0.15
Nodes (12): 1. Recall before writing, 2. Save context, 3. Hand off work, 4. Validate the vault, MCP Setup, Recall is evidence, not certainty, Runtime Prerequisite, Trust And Data Boundaries (+4 more)

### Community 133 - "rules"
Cohesion: 0.15
Nodes (12): apis, meowwave@v1, extends, root, x-openapi-ts, rules, no-unresolved-refs, operation-operationId-unique (+4 more)

### Community 134 - "TESTS.md — Test Assets and Required Test Points"
Cohesion: 0.17
Nodes (11): 1. Test Entry Points, 2. Test Asset Map, 3. Cross-Boundary Contract Evidence, 4. Required Test Points, 5. Manual Verification Exits, 6. Current Gaps and Actions, 7. Maintenance Triggers, TEST-API-001 — Cross-Boundary Interface Contract (+3 more)

### Community 135 - "ROADMAP.md"
Cohesion: 0.17
Nodes (8): Windows, Клиент MeowWave, Подключение к серверу, MeowWave Mobile, План реализации MeowWave, MeowWave, Сборка и запуск на Windows, Установщики и разработка

### Community 136 - "OfflineGrant"
Cohesion: 0.14
Nodes (3): offline_grant_checks_pin_subject_device_signature_and_time(), OFFLINE_TTL_SECONDS, OfflineGrant

### Community 138 - "TESTS.md — Test Assets and Required Test Points"
Cohesion: 0.17
Nodes (11): 1. Test Entry Points, 2. Test Asset Map, 3. Cross-Boundary Contract Evidence, 4. Required Test Points, 5. Manual Verification Exits, 6. Current Gaps and Actions, 7. Maintenance Triggers, TEST-API-001 — Cross-Boundary Interface Contract (+3 more)

### Community 139 - "checks.yml"
Cohesion: 0.17
Nodes (10): Стратегия тестирования MeowWave, env, RUST_VERSION, name, on, pull_request, push, permissions (+2 more)

### Community 140 - "BUSINESS_RULES.md"
Cohesion: 0.22
Nodes (5): graphify, MeowWave, Критерии приёмки MeowWave, Инструкции для разработки MeowWave, Бизнес-правила MeowWave

### Community 141 - "compilerOptions"
Cohesion: 0.18
Nodes (10): compilerOptions, lib, module, moduleResolution, noEmit, skipLibCheck, strict, target (+2 more)

### Community 142 - "server/src/lib.rs"
Cohesion: 0.35
Nodes (3): health_router(), healthy(), readiness()

### Community 143 - "ensure_runs"
Cohesion: 0.13
Nodes (13): ensure_runs(), has_run(), insert_run(), publish_weekly(), ISSUANCE_RETENTION_DAYS, record_issuances(), CollectionKind, DailyMix (+5 more)

### Community 144 - "header"
Cohesion: 0.30
Nodes (7): ScoringSource, Embedding, Tags, batch_json(), item_json(), page(), response()

### Community 145 - "ContextKind"
Cohesion: 0.20
Nodes (10): ContextKind, Album, Mix, Playlist, Queue, Radio, Thematic, Track (+2 more)

### Community 146 - "Kind"
Cohesion: 0.22
Nodes (9): Kind, Checkpoint, Error, Finish, Interrupted, Pause, Resume, Seek (+1 more)

### Community 149 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 150 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 151 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 152 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 153 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 154 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 155 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 156 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 157 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 158 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 159 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 160 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 161 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 162 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 163 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 164 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 165 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 166 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 167 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 168 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 169 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 170 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 171 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 172 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 173 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 174 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 175 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 176 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 177 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 178 - "interface"
Cohesion: 0.25
Nodes (7): interface, brand_color, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 179 - "OBSERVATIONS.md"
Cohesion: 0.25
Nodes (6): Каталог функций MeowWave, Карта интерфейсов, Метод и границы, Механизмы и доказательства, Противоречия и решения, Служебный отчёт исследования MeowWave

### Community 180 - "interface"
Cohesion: 0.29
Nodes (6): interface, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 181 - "resolve_track"
Cohesion: 0.14
Nodes (11): resolve_track(), search_key(), CANDIDATE_LIMIT, ItemState, Duplicate, Exact, Probable, Unavailable (+3 more)

### Community 182 - "interface"
Cohesion: 0.29
Nodes (6): interface, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 183 - "Status"
Cohesion: 0.33
Nodes (6): Status, Applied, Blocked, Conflict, Duplicate, Rejected

### Community 184 - "Ход реализации"
Cohesion: 0.33
Nodes (5): Блокирующие проблемы, Результаты проверок, Следующий шаг, Текущее состояние, Ход реализации

### Community 185 - "schema.d.ts"
Cohesion: 0.33
Nodes (5): components, $defs, operations, paths, webhooks

### Community 186 - "REGRESSION.md — Module Regression Ledger"
Cohesion: 0.40
Nodes (4): Module 01 — Data Ingestion, Module 02 — Cleaning, Module 04 — Temporary Utility, REGRESSION.md — Module Regression Ledger

### Community 187 - "TrackEvent"
Cohesion: 0.40
Nodes (5): TrackEvent, Active, Ended, Failed, Unsupported

### Community 189 - "REGRESSION.md — Module Regression Ledger"
Cohesion: 0.40
Nodes (4): Module 01 — Data Ingestion, Module 02 — Cleaning, Module 04 — Temporary Utility, REGRESSION.md — Module Regression Ledger

### Community 190 - "job_status"
Cohesion: 0.50
Nodes (11): poll(), poll_creates_a_verified_backup_snapshot(), concurrent_analysis_limit_respected(), lease_loss_triggers_retry_with_backoff(), no_transient_residue_after_failure(), no_transient_residue_after_success(), ready_vector_cancels_the_task(), reenqueue_does_not_create_duplicates() (+3 more)

### Community 198 - "daily_slot"
Cohesion: 0.21
Nodes (11): SLOT_HOUR_MS, daily_slot(), slot_hour_ms(), clock(), exhausted_backup_attempts_close_job_and_row_together(), add_job(), daily_seed_rows(), failed_publish_backs_off_and_keeps_the_fence() (+3 more)

### Community 199 - "ImportSource"
Cohesion: 0.15
Nodes (10): ImportSource, Csv, LocalFiles, M3u, M3u8, Manual, .NAMES, Spotify (+2 more)

### Community 200 - "tests/fixtures.rs"
Cohesion: 0.36
Nodes (10): aggregate_queue_follows_the_dirty_day_marks(), poll_recomputes_dirty_days_from_the_source_events(), add_embedding_vector(), add_listening_fixture(), add_radio_seed_fixture(), add_user(), DAY_START, dirty_days() (+2 more)

### Community 201 - "AudioError"
Cohesion: 0.21
Nodes (9): AudioError, AudioFormatUnsupported, AudioLinkStorageUnavailable, AudioPlaybackFailed, AudioProfileUnavailable, AudioUnavailable, FileMissing, SeekUnsupported (+1 more)

### Community 202 - "Kind"
Cohesion: 0.20
Nodes (10): Kind, Checkpoint, Error, Finish, Interrupted, Pause, Resume, Seek (+2 more)

### Community 203 - "ConfigError"
Cohesion: 0.43
Nodes (4): ConfigError, Invalid, Missing, parse_env()

### Community 204 - "scheduler/mod.rs"
Cohesion: 0.29
Nodes (4): BACKUP_JOB_KIND, POLL, RESTORE_JOB_KIND, run_snapshot_jobs()

### Community 205 - "PlaylistRemovalConflicts.vue"
Cohesion: 0.23
Nodes (10): conflicts, emit, failed, load(), props, resolve(), resolving, { t } (+2 more)

### Community 206 - "PlaylistRenameConflicts.vue"
Cohesion: 0.23
Nodes (10): conflicts, emit, failed, load(), props, resolve(), resolving, { t } (+2 more)

### Community 207 - "usePlaybackQueue.ts"
Cohesion: 0.33
Nodes (9): isQueueItem(), QueueItem, readQueue(), usePlaybackQueue(), add(), move(), remove(), save() (+1 more)

### Community 208 - "bootstrap_admin"
Cohesion: 0.25
Nodes (5): audit_failure_rolls_back_the_administrator(), concurrent_bootstrap_attempts_on_the_same_file_create_one_admin(), count(), PASSWORD, stores_only_a_verifiable_hash_and_records_the_creation()

### Community 209 - "scripts"
Cohesion: 0.22
Nodes (9): scripts, build, dev, lint, lint:code, lint:styles, tauri, test (+1 more)

### Community 210 - "auth.test.ts"
Cohesion: 0.28
Nodes (8): android, enter(), mount, recording, signIn(), submit(), user, windows

### Community 211 - "scheduler/aggregate.rs"
Cohesion: 0.25
Nodes (5): AGGREGATE_ERROR, AGGREGATE_JOB_KIND, BATCH, enqueue(), recompute_day()

## Knowledge Gaps
- **226 isolated node(s):** `Tags`, `Embedding`, `EmptyAudio`, `MemoryExceeded`, `ZeroNorm` (+221 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 1730 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **13 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `AuthFailure` connect `AuthFailure` to `json`, `radio/handlers.rs`, `taste.rs`, `admin.rs`, `ensure_runs`, `header`, `auth/login.rs`, `list`, `src/imports.rs`, `list_recent`, `local_peer`, `push.rs`, `config.rs`, `collections/handlers.rs`, `src/catalog.rs`, `src/playlists.rs`, `sync/snapshots.rs`, `pipeline.rs`, `sync.rs`, `registration.rs`, `auth/admin_backups.rs`, `list`, `now_ms`, `auth/preferences.rs`, `embeddings.rs`, `resolve_track`, `search.rs`, `require_active`, `seal`, `collection.rs`, `start_stream`, `proposals.rs`, `set`, `stats.rs`, `sync/availability.rs`, `listening.rs`, `auth/refresh.rs`, `apply`, `next.rs`, `seeds.rs`, `list_history`?**
  _High betweenness centrality (0.059) - this node is a cross-community bridge._
- **Are the 39 inferred relationships involving `AuthFailure` (e.g. with `apply()` and `apply_item()`) actually correct?**
  _`AuthFailure` has 39 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Tags`, `Embedding`, `EmptyAudio` to the rest of the system?**
  _226 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `json` be split into smaller, more focused modules?**
  _Cohesion score 0.05045454545454545 - nodes in this community are weakly interconnected._
- **Why does `vue` connect `vue` to `client/package.json`, `AccountPage.vue`, `vue-i18n`, `AccountDevices.vue`, `LibraryPanel.vue`, `i18n/index.ts`, `platform/index.ts`, `App.vue`, `PlaylistRemovalConflicts.vue`, `parsers.ts`, `usePlaybackQueue.ts`, `PlaylistRenameConflicts.vue`, `WorkspacePage.vue`, `auth.test.ts`, `PlaylistTracks.vue`?**
  _High betweenness centrality (0.025) - this node is a cross-community bridge._
- **Are the 5 inferred relationships involving `AuthError` (e.g. with `apply()` and `storage_error()`) actually correct?**
  _`AuthError` has 5 INFERRED edges - model-reasoned connections that need verification._
- **Should `scheduler/queue.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.12903225806451613 - nodes in this community are weakly interconnected._