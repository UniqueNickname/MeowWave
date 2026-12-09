# Graph Report - MeowWave  (2026-12-09)

## Corpus Check
- 564 files · ~284,487 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 10 file(s) not represented in the graph (top: (none) 5, .scss 3, .ico 1)

## Summary
- 5205 nodes · 12623 edges · 241 communities (226 shown, 15 thin omitted)
- Extraction: 89% EXTRACTED · 11% INFERRED · 0% AMBIGUOUS · INFERRED: 1356 edges (avg confidence: 0.81)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `cd77d8fa`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- user_id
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
- setup
- config.rs
- recommendations/mod.rs
- src/catalog.rs
- src/playlists.rs
- json
- api.rs
- auth/catalog.rs
- sync/snapshots.rs
- pipeline.rs
- sync.rs
- windows.rs
- registration.rs
- auth/admin_backups.rs
- path
- journal.rs
- conflicts/creation.rs
- list
- .agents/skills/docs-governance/scripts/module_audit.py
- local_peer
- auth/preferences.rs
- embeddings.rs
- Engine
- search.rs
- require_active
- seal
- DATABASE_SERVER.md
- collection.rs
- catalog_releases.rs
- LyricsPanel.vue
- proposals.rs
- set
- admin_accounts.rs
- Machine Learning Engineering Workflow
- AccountDevices.vue
- AuthFailure
- retention.rs
- stats.rs
- Machine Learning Engineering Workflow
- sync/availability.rs
- TRACEABILITY.md
- me_collections.rs
- RECOMMENDATIONS.md
- Domain Context and Decision Handoff
- vue
- AudioService
- arc
- Boost
- downloads/windows.rs
- listening.rs
- Domain Context and Decision Handoff
- server
- offline.rs
- tauri.conf.json
- auth/refresh.rs
- lrc/tests.rs
- tests/admin_backups.rs
- tests/admin_jobs.rs
- restore_apply.rs
- DECISIONS.md
- E2E Testing Patterns
- now_ms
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
- playlists/cache.rs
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
- managed.rs
- seal
- TESTS.md — Test Assets and Required Test Points
- checks.yml
- BUSINESS_RULES.md
- compilerOptions
- Json
- ensure_runs
- sources.rs
- ContextKind
- ExternalSearchPanel.vue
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
- open_database
- youtube.rs
- REGRESSION.md — Module Regression Ledger
- ServerConfig
- meowwave-client
- meowwave-server
- slot_hour_ms
- ImportSource
- ProviderPolicy
- AudioError
- Kind
- ConfigError
- scheduler/mod.rs
- PlaylistCreationConflicts.vue
- confirm
- useAccountSession.ts
- bootstrap_admin
- service.rs
- vue
- create_preview
- external.rs
- LyricsError
- lrclib.rs
- update_schedule
- recommendations/models.rs
- lyrics/cache.rs
- insert_run
- provider/tests.rs
- embedding_scoring.rs
- uses
- lyrics_profile.rs
- lrclib/tests.rs
- DEPLOYMENT.md
- ItemState
- check-file-length.py
- PlaybackState
- Current
- refresh
- jobs
- DOWNLOADS.md
- UI_GUIDELINES.md
- steps
- run
- with
- Открытые вопросы MeowWave
- steps
- steps

## God Nodes (most connected - your core abstractions)
1. `AuthFailure` - 245 edges
2. `AuthError` - 188 edges
3. `AuthClient` - 117 edges
4. `local_peer()` - 99 edges
5. `now_ms()` - 84 edges
6. `AudioError` - 81 edges
7. `require_active()` - 65 edges
8. `AuthState` - 57 edges
9. `auth_router()` - 56 edges
10. `Session` - 48 edges

## Surprising Connections (you probably didn't know these)
- `Корректировка MW-03–MW-05 после ревью` --references--> `send()`  [EXTRACTED]
  docs/IMPLEMENTATION_PROGRESS.md → apps/client/src-tauri/src/auth/api.rs
- `Музыкальные источники MeowWave` --references--> `LyricsProvider`  [INFERRED]
  docs/MUSIC_PROVIDERS.md → apps/client/src/features/lyrics/model/types.ts
- `Матрица требований MeowWave` --references--> `LyricsProvider`  [INFERRED]
  docs/TRACEABILITY.md → apps/client/src/features/lyrics/model/types.ts
- `Тексты песен MeowWave` --references--> `LyricsProvider`  [INFERRED]
  docs/LYRICS.md → apps/client/src/features/lyrics/model/types.ts
- `API MeowWave` --references--> `Artist`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/catalog.ts

## Import Cycles
- 1-file cycle: `apps/client/src-tauri/src/auth.rs -> apps/client/src-tauri/src/auth.rs`
- 2-file cycle: `apps/client/src-tauri/src/audio.rs -> apps/client/src-tauri/src/audio/windows.rs -> apps/client/src-tauri/src/audio.rs`
- 2-file cycle: `apps/client/src-tauri/src/audio/windows.rs -> apps/client/src-tauri/src/audio/windows/engine.rs -> apps/client/src-tauri/src/audio/windows.rs`
- 2-file cycle: `apps/client/src-tauri/src/auth/local_audio/retention.rs -> apps/client/src-tauri/src/auth/local_audio/retention/quarantine.rs -> apps/client/src-tauri/src/auth/local_audio/retention.rs`
- 2-file cycle: `apps/client/src-tauri/src/auth.rs -> apps/client/src-tauri/src/auth/api.rs -> apps/client/src-tauri/src/auth.rs`
- 2-file cycle: `apps/server/src/auth/admin.rs -> apps/server/src/auth/admin/accounts.rs -> apps/server/src/auth/admin.rs`
- 2-file cycle: `apps/server/src/auth/admin.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin.rs`
- 2-file cycle: `apps/server/src/auth/admin_backups.rs -> apps/server/src/auth/admin_backups/restore_plans.rs -> apps/server/src/auth/admin_backups.rs`
- 2-file cycle: `apps/server/src/auth/admin_backups.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_backups.rs`
- 2-file cycle: `apps/server/src/auth/admin_jobs.rs -> apps/server/src/auth/admin_jobs/schedule.rs -> apps/server/src/auth/admin_jobs.rs`
- 2-file cycle: `apps/server/src/auth/admin_jobs.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_jobs.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/login/failure.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/password.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/preferences.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/session.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/playlists.rs -> apps/server/src/playlists/items.rs -> apps/server/src/playlists.rs`
- 2-file cycle: `apps/server/src/playlists.rs -> apps/server/src/playlists/likes.rs -> apps/server/src/playlists.rs`
- 2-file cycle: `apps/server/src/recommendations/collections/handlers.rs -> apps/server/src/recommendations/collections/mod.rs -> apps/server/src/recommendations/collections/handlers.rs`
- 2-file cycle: `apps/server/src/recommendations/collections/handlers.rs -> apps/server/src/recommendations/mod.rs -> apps/server/src/recommendations/collections/handlers.rs`
- 2-file cycle: `apps/client/src-tauri/src/auth/playlists/outbox/mod.rs -> apps/client/src-tauri/src/auth/sync_snapshot.rs -> apps/client/src-tauri/src/auth/playlists/outbox/mod.rs`

## Communities (241 total, 15 thin omitted)

### Community 0 - "user_id"
Cohesion: 0.10
Nodes (51): availability_filters_the_pool(), collections_are_published_once_and_paginated(), compatible_vectors_are_exposed_for_both_recordings(), embedding_scoring_source_visible_with_vectors(), hex_blob(), MODEL_DIM, MODEL_ID, MODEL_VERSION (+43 more)

### Community 1 - "scheduler/queue.rs"
Cohesion: 0.13
Nodes (20): AGGREGATE_ERROR, AGGREGATE_JOB_KIND, BATCH, enqueue(), process(), recompute_day(), process(), claim() (+12 more)

### Community 2 - "client/package.json"
Cohesion: 0.04
Nodes (55): dependencies, @fontsource-variable/literata@^5.3.0, @fontsource-variable/manrope@^5.3.0, @fontsource-variable/roboto-condensed@^5.3.0, @meowwave/api-client@file:../../packages/api-client, @tauri-apps/api@^2.0.0, vue@^3.5.0, vue-i18n@^11.0.0 (+47 more)

### Community 3 - "i18n/index.ts"
Cohesion: 0.03
Nodes (51): @lucide/vue@^1.87.0, reportState, { t, locale }, versions, confirmation, invite, password, registering (+43 more)

### Community 4 - "sync_snapshot.rs"
Cohesion: 0.10
Nodes (23): Cache, MAX_PAYLOAD_BYTES, MAX_ROWS, MIGRATIONS, PAGE_SIZE, PATH, apply(), Change (+15 more)

### Community 5 - "AuthClient"
Cohesion: 0.16
Nodes (29): AuthClient, can_fallback(), is_local(), create_playlist(), InsertAction, Insert, ItemsPage, PAGE_SIZE (+21 more)

### Community 6 - "outbox/mod.rs"
Cohesion: 0.07
Nodes (32): acknowledge(), acknowledge_listening(), prune_confirmed(), encode_batch(), BATCH_LIMIT, BatchReply, ItemEdit, Insert (+24 more)

### Community 7 - "src-tauri/src/auth.rs"
Cohesion: 0.09
Nodes (19): allow_new_session(), auth_connect(), auth_logout(), auth_profile(), ConnectInput, ConnectRequest, DeviceInput, LocalAudioProfile (+11 more)

### Community 8 - "platform/index.ts"
Cohesion: 0.05
Nodes (63): search(), cancel(), emit, error, items, refresh(), status, { t } (+55 more)

### Community 9 - "taste.rs"
Cohesion: 0.10
Nodes (41): build_horizon(), calculate(), CONFIG_VERSION, DailySignal, DAY_MS, fresh_snapshot(), get_profile(), Horizon (+33 more)

### Community 10 - "App.vue"
Cohesion: 0.06
Nodes (24): libraryRevision, { locale, t }, nativeApp, navigate(), readSection(), section, session, syncSection() (+16 more)

### Community 11 - "admin.rs"
Cohesion: 0.07
Nodes (26): AccountRow, create_user(), reset_password(), update_user(), AccountStatus, Active, Blocked, AccountUpdate (+18 more)

### Community 12 - "Security Checklist"
Cohesion: 0.04
Nodes (48): 10. Dependency Security, 1. Secrets Management, 2. Input Validation, 3. SQL Injection Prevention, 4. Authentication & Authorization, 5. XSS Prevention, 6. CSRF Protection, 7. Rate Limiting (+40 more)

### Community 13 - "Security Checklist"
Cohesion: 0.04
Nodes (48): 10. Dependency Security, 1. Secrets Management, 2. Input Validation, 3. SQL Injection Prevention, 4. Authentication & Authorization, 5. XSS Prevention, 6. CSRF Protection, 7. Rate Limiting (+40 more)

### Community 14 - "parsers.ts"
Cohesion: 0.09
Nodes (39): matchKey(), normalizeText(), baseName(), CSV_HEADER_ALIASES, decodeCollectionText(), detectFormat(), isAbsoluteLocation(), JsonRecordShape (+31 more)

### Community 15 - "WorkspacePage.vue"
Cohesion: 0.05
Nodes (41): WorkspaceSection, useCatalog(), load(), show(), toggleLike(), { account, session, section, updateLibrary, libraryRevision }, addError, adding (+33 more)

### Community 16 - "Test-Driven Development Workflow"
Cohesion: 0.04
Nodes (45): 1. Tests BEFORE Code, 2. Coverage Requirements, 3. Test Types, API Integration Test Pattern, Best Practices, Bun Native Test Pattern (`bun:test`), CI/CD Integration, Common Testing Mistakes to Avoid (+37 more)

### Community 17 - "Test-Driven Development Workflow"
Cohesion: 0.04
Nodes (45): 1. Tests BEFORE Code, 2. Coverage Requirements, 3. Test Types, API Integration Test Pattern, Best Practices, Bun Native Test Pattern (`bun:test`), CI/CD Integration, Common Testing Mistakes to Avoid (+37 more)

### Community 18 - "auth/login.rs"
Cohesion: 0.09
Nodes (13): ACCESS_TTL_MS, Account, AuthState, Device, IssuedSession, Login, login(), Platform (+5 more)

### Community 19 - ".agents/skills/docs-governance/scripts/audit-docs.py"
Cohesion: 0.14
Nodes (37): adr_identifier(), apply_custom_roles(), check_adr(), check_adr_lifecycle(), check_artifacts(), check_context(), check_derived_history_index(), check_log() (+29 more)

### Community 20 - "src/imports.rs"
Cohesion: 0.11
Nodes (12): ConfirmInput, ConfirmResult, Counts, ImportedLine, ItemRow, MAX_ITEMS, ORDER_GAP, PREVIEW_TTL_MS (+4 more)

### Community 21 - "AuthError"
Cohesion: 0.07
Nodes (40): client(), AuthError, AccountBlocked, AccountDeleted, AuthAlreadyConnected, AuthForbidden, AuthInvalidCredentials, AuthReauthRequired (+32 more)

### Community 22 - "local_peer"
Cohesion: 0.11
Nodes (18): create_job(), JOB_COLUMNS, job_json(), job_json_by_id(), JOB_STATUSES, JobInput, JobKind, DailyMix (+10 more)

### Community 23 - "Coding Standards & Best Practices"
Cohesion: 0.05
Nodes (41): 1. Long Functions, 1. Readability First, 2. Deep Nesting, 2. KISS (Keep It Simple, Stupid), 3. DRY (Don't Repeat Yourself), 3. Magic Numbers, 4. YAGNI (You Aren't Gonna Need It), API Design Standards (+33 more)

### Community 24 - "Path"
Cohesion: 0.15
Nodes (37): adr_identifier(), apply_custom_roles(), check_adr(), check_adr_lifecycle(), check_artifacts(), check_context(), check_derived_history_index(), check_log() (+29 more)

### Community 25 - "Coding Standards & Best Practices"
Cohesion: 0.05
Nodes (41): 1. Long Functions, 1. Readability First, 2. Deep Nesting, 2. KISS (Keep It Simple, Stupid), 3. DRY (Don't Repeat Yourself), 3. Magic Numbers, 4. YAGNI (You Aren't Gonna Need It), API Design Standards (+33 more)

### Community 26 - "API Design Patterns"
Cohesion: 0.05
Nodes (38): API Design Checklist, API Design Patterns, Authentication and Authorization, Authorization Patterns, Collection Response (with Pagination), Common Mistakes, Cursor-Based (Scalable), Error Response (+30 more)

### Community 27 - "re"
Cohesion: 0.12
Nodes (20): _html_comment_end(), inline_link_targets(), _is_escaped(), markdown_link_targets(), normalize_link_target(), normalize_reference_label(), reference_link_targets(), without_fenced_code() (+12 more)

### Community 28 - "scheduler/embedding.rs"
Cohesion: 0.25
Nodes (8): AnalysisError, EmptyAudio, MemoryExceeded, NonFinite, ZeroNorm, AudioAnalyzer, check_memory_limit(), SyntheticAnalyzer

### Community 29 - "API Design Patterns"
Cohesion: 0.05
Nodes (38): API Design Checklist, API Design Patterns, Authentication and Authorization, Authorization Patterns, Collection Response (with Pagination), Common Mistakes, Cursor-Based (Scalable), Error Response (+30 more)

### Community 30 - "push.rs"
Cohesion: 0.13
Nodes (23): ActiveAccount, apply_delete(), apply(), Batch, dependencies_succeeded(), DesiredState, ItemEdit, Insert (+15 more)

### Community 31 - "PlaylistTracks.vue"
Cohesion: 0.06
Nodes (48): usePlaylists(), create(), load(), remove(), send(), cached, changesPending, cursor (+40 more)

### Community 32 - "catalog_embeddings.rs"
Cohesion: 0.14
Nodes (31): AURORA, author_id(), CANDIDATE_MODEL_ID, COMET, COMET_DUP, component(), contributor(), DISABLED_MODEL_ID (+23 more)

### Community 33 - "setup"
Cohesion: 0.14
Nodes (49): open_database(), availability_reports_are_private_device_scoped_and_retry_safe(), availability_snapshot_recovers_each_device_and_resumes_ordered_pull(), reads_the_shared_recording_catalog_and_follows_merged_ids(), searches_normalized_titles_credits_and_aliases(), lists_only_owned_devices_and_revokes_all_sessions_of_the_selected_device(), likes_are_private_versioned_and_retry_safe(), sync_push_likes_reuse_versions_and_receipts() (+41 more)

### Community 34 - "config.rs"
Cohesion: 0.10
Nodes (29): publish_daily(), publish_thematic(), publish_weekly(), DAILY_FAMILIAR, DAILY_FAMILIAR_PCT, DAILY_FRESH, PER_ARTIST, PER_ARTIST_RELAX (+21 more)

### Community 36 - "src/catalog.rs"
Cohesion: 0.10
Nodes (16): Artist, EMBEDDING_BODY_LIMIT, EMBEDDING_WINDOW, EMBEDDING_WRITES_PER_WINDOW, get_recording(), list_recordings(), ListQuery, track_select! (+8 more)

### Community 37 - "src/playlists.rs"
Cohesion: 0.16
Nodes (16): apply_create(), apply_edit(), create(), get_playlist(), Library, list(), ListQuery, Page (+8 more)

### Community 38 - "json"
Cohesion: 0.14
Nodes (10): change_password(), PasswordChange, RecentEntity, external_source_identity_survives_repeated_publication(), publishes_metadata_once_and_keeps_conflicting_versions_separate(), rejects_inactive_and_invalid_proposals_and_rolls_back_partial_writes(), evidence(), respects_all_protection_reasons_and_invalidates_stale_evidence() (+2 more)

### Community 39 - "api.rs"
Cohesion: 0.14
Nodes (17): allows_https_and_only_literal_loopback_for_http(), bounded_body(), endpoint(), RESPONSE_LIMIT, retry_after(), send(), send_empty(), send_json() (+9 more)

### Community 40 - "auth/catalog.rs"
Cohesion: 0.08
Nodes (36): enqueue(), FileState, Available, Missing, Removed, Report, Artist, attach_local_info() (+28 more)

### Community 41 - "sync/snapshots.rs"
Cohesion: 0.09
Nodes (16): SELECT_TRACK, SELECT_PLAYLIST, collect(), create(), Entry, INSERT_BATCH, LIFETIME_MS, MAX_ACTIVE (+8 more)

### Community 42 - "pipeline.rs"
Cohesion: 0.07
Nodes (38): Candidate, ARTIST_POOL_LIMIT, balanced_sources(), balances_sources_without_spending_budget_on_duplicates(), build_pool(), CHUNK, HorizonSlice, ProfileJson (+30 more)

### Community 43 - "sync.rs"
Cohesion: 0.11
Nodes (12): Change, Cursor, Page, page_limit(), PageQuery, Payload, pull(), pull_context() (+4 more)

### Community 44 - "windows.rs"
Cohesion: 0.06
Nodes (3): pick_file(), select_file(), TICKS_PER_MS

### Community 45 - "registration.rs"
Cohesion: 0.13
Nodes (15): bootstrap_admin(), BootstrapError, AlreadyInitialized, Clock, InvalidPassword, InvalidUsername, PasswordHash, Storage (+7 more)

### Community 46 - "auth/admin_backups.rs"
Cohesion: 0.11
Nodes (20): audit(), BACKUP_COLUMNS, backup_filename(), backup_json(), BackupRow, backups_dir(), BackupsQuery, create_backup() (+12 more)

### Community 47 - "path"
Cohesion: 0.08
Nodes (18): main(), MIGRATIONS, sqlite_options(), BACKUP_ERROR, backup_file(), fail(), MAX_ATTEMPTS, catalog_migration_rolls_back_on_conflict_and_preserves_existing_accounts() (+10 more)

### Community 48 - "journal.rs"
Cohesion: 0.11
Nodes (24): a_failed_write_retries_the_same_checkpoint(), add_range(), Attempt, CHECKPOINT, Context, counts_audible_time_and_merges_replayed_ranges(), Event, Journal (+16 more)

### Community 49 - "conflicts/creation.rs"
Cohesion: 0.29
Nodes (9): CreationConflict, CreationResolution, Discard, Retry, playlist_creation_conflicts(), read_creation_conflicts(), resolve_creation(), resolve_playlist_creation() (+1 more)

### Community 50 - "list"
Cohesion: 0.12
Nodes (15): Action, Insert, Move, Remove, apply(), apply_item(), available_key(), GAP (+7 more)

### Community 51 - ".agents/skills/docs-governance/scripts/module_audit.py"
Cohesion: 0.09
Nodes (8): AuditReport, carrier_candidates(), check_modules(), LinkChecker, AuditReport, carrier_candidates(), check_modules(), LinkChecker

### Community 52 - "local_peer"
Cohesion: 0.27
Nodes (6): Device, DeviceQuery, DeviceRow, list_devices(), revoke_device(), local_peer()

### Community 53 - "auth/preferences.rs"
Cohesion: 0.14
Nodes (15): apply(), get(), HistoryVisibility, Private, load(), Outcome, Applied, Conflict (+7 more)

### Community 54 - "embeddings.rs"
Cohesion: 0.14
Nodes (16): accepts_only_lowercase_hex_digests(), applied(), digest_matches_sha256_hex(), EmbeddingInput, EmbeddingWrite, input(), input_validation_covers_vector_bounds_and_provenance(), normalized_vector() (+8 more)

### Community 55 - "Engine"
Cohesion: 0.13
Nodes (8): Engine, playback(), Track, TrackEvent, Active, Ended, Failed, Unsupported

### Community 56 - "search.rs"
Cohesion: 0.11
Nodes (15): SELECT_RELEASE, fts_query(), Hit, load_items(), search_catalog(), SearchItem, Artist, Recording (+7 more)

### Community 57 - "require_active"
Cohesion: 0.22
Nodes (14): require_active(), Catalog, decode_cursor(), encode_cursor(), get_artist(), get_release(), list_artist_releases(), list_release_recordings() (+6 more)

### Community 58 - "seal"
Cohesion: 0.14
Nodes (12): create_invite(), created(), MAX_TTL_SECONDS, NewInvite, Receipt, RETRY_WINDOW_MS, fresh_token(), authenticate() (+4 more)

### Community 59 - "DATABASE_SERVER.md"
Cohesion: 0.29
Nodes (5): Пользователи и авторизация MeowWave, Локальная база MeowWave, Центральная база данных MeowWave, Офлайн-режим MeowWave, Синхронизация MeowWave

### Community 60 - "collection.rs"
Cohesion: 0.27
Nodes (11): Collections, list(), list_albums(), list_followed(), PageQuery, response(), router(), set() (+3 more)

### Community 61 - "catalog_releases.rs"
Cohesion: 0.15
Nodes (18): ARTIST_A, ARTIST_B, artist_and_release_details_follow_the_published_contract(), artist_releases_and_release_recordings_walk_keyset_pages(), cursors_never_cross_entities_or_users(), GROUP_ONE, ids(), login() (+10 more)

### Community 62 - "LyricsPanel.vue"
Cohesion: 0.09
Nodes (42): NativeLyricsResponse, readOfflineLyrics(), resolveLyrics(), ADR-0013, LyricsCachePolicy, LyricsErrorCode, LyricsFormat, LyricsLicensePolicy (+34 more)

### Community 63 - "proposals.rs"
Cohesion: 0.16
Nodes (10): created(), ExternalIds, insert_recording(), MetadataProposal, propose_recording(), Provenance, EmbeddedTags, Manual (+2 more)

### Community 64 - "set"
Cohesion: 0.14
Nodes (10): apply_like(), LikeOutcome, Applied, Conflict, Duplicate, LikeRow, LikeState, list() (+2 more)

### Community 65 - "admin_accounts.rs"
Cohesion: 0.18
Nodes (21): admin_creates_an_account_with_a_single_use_temporary_password(), admin_routes_reject_anonymous_callers_and_plain_users(), admin_resets_passwords_and_revokes_every_session(), admin_updates_roles_and_status_with_version_checks(), activate(), call(), call_key(), call_key_from() (+13 more)

### Community 66 - "Machine Learning Engineering Workflow"
Cohesion: 0.09
Nodes (22): 1. Define the Prediction Contract, 2. Lock the Data Contract, 3. Build a Reproducible Pipeline, 4. Evaluate Before Promotion, 5. Package for Serving, 6. Operate the Model, Anti-Patterns, Core Workflow (+14 more)

### Community 67 - "AccountDevices.vue"
Cohesion: 0.14
Nodes (15): currentId, cursor, dateFormat, devices, emit, loadDevices(), loadFailed, loading (+7 more)

### Community 68 - "AuthFailure"
Cohesion: 0.04
Nodes (43): AuthFailure, AccountBlocked, AccountDeleted, ArtistNotFound, BackupNotFound, BackupNotRestorable, Conflict, Credentials (+35 more)

### Community 69 - "retention.rs"
Cohesion: 0.11
Nodes (25): AudioService, batch(), canonical_key(), CLOCK_TOLERANCE_MS, Entry, Evidence, has_pending(), local_now() (+17 more)

### Community 70 - "stats.rs"
Cohesion: 0.14
Nodes (11): day_label(), counts_only_the_parts_of_intervals_inside_the_rolling_window(), Cursor, Dimension, Artist, Context, Recording, list_stats() (+3 more)

### Community 71 - "Machine Learning Engineering Workflow"
Cohesion: 0.09
Nodes (22): 1. Define the Prediction Contract, 2. Lock the Data Contract, 3. Build a Reproducible Pipeline, 4. Evaluate Before Promotion, 5. Package for Serving, 6. Operate the Model, Anti-Patterns, Core Workflow (+14 more)

### Community 72 - "sync/availability.rs"
Cohesion: 0.22
Nodes (14): iso_time(), apply(), Availability, FileState, Available, Missing, Removed, Outcome (+6 more)

### Community 73 - "TRACEABILITY.md"
Cohesion: 0.11
Nodes (9): Администрирование MeowWave, Архитектура MeowWave, Аудиодвижок MeowWave, Статистика прослушиваний MeowWave, Музыкальные метаданные MeowWave, Общий клиент MeowWave, Социальные возможности MeowWave, Технологический стек MeowWave (+1 more)

### Community 74 - "me_collections.rs"
Cohesion: 0.22
Nodes (15): ARTIST_A, GROUP_ONE, GROUP_SINGLE, GROUP_THREE, GROUP_TWO, login(), PASSWORD, protected() (+7 more)

### Community 75 - "RECOMMENDATIONS.md"
Cohesion: 0.25
Nodes (4): Моя волна MeowWave, Радиостанции MeowWave, Рекомендательная система MeowWave, Тематические подборки MeowWave

### Community 76 - "Domain Context and Decision Handoff"
Cohesion: 0.10
Nodes (18): Source and adaptation, ADR Handoff: Reuse the Existing Capability, Anti-Patterns, Attribution, Domain Context and Decision Handoff, Domain Context Artifact: Domain Language Only, Examples, How It Works (+10 more)

### Community 77 - "vue"
Cohesion: 0.36
Nodes (9): failure(), retryable, useLibrarySync(), cancelTimer(), onVisibilityChange(), schedule(), update(), wake() (+1 more)

### Community 78 - "AudioService"
Cohesion: 0.09
Nodes (34): Action, Pause, Play, Seek, Snapshot, Stop, Volume, audio_control() (+26 more)

### Community 79 - "arc"
Cohesion: 0.22
Nodes (4): event_pending(), offline_playlist_converges_on_two_devices_after_a_lost_receipt(), playlist_page(), seed_event()

### Community 81 - "downloads/windows.rs"
Cohesion: 0.13
Nodes (20): profile_scope(), ProfileScope, Phase, Canceled, Committing, Downloading, Failed, Ready (+12 more)

### Community 82 - "listening.rs"
Cohesion: 0.18
Nodes (9): apply(), CLOCK_TOLERANCE_MS, Context, Event, MAX_MS, apply(), backfill_playback_attempts(), LegacyEvent (+1 more)

### Community 83 - "Domain Context and Decision Handoff"
Cohesion: 0.10
Nodes (18): Source and adaptation, ADR Handoff: Reuse the Existing Capability, Anti-Patterns, Attribution, Domain Context and Decision Handoff, Domain Context Artifact: Domain Language Only, Examples, How It Works (+10 more)

### Community 84 - "server"
Cohesion: 0.25
Nodes (8): server, os, runs-on, steps, strategy, timeout-minutes, fail-fast, matrix

### Community 85 - "offline.rs"
Cohesion: 0.18
Nodes (8): Claims, Grant, Grant<'a>, Header, Key, MAX_GRANT_BYTES, MAX_LIFETIME, OfflineAccess

### Community 86 - "tauri.conf.json"
Cohesion: 0.10
Nodes (19): minSdkVersion, app, security, windows, build, beforeBuildCommand, beforeDevCommand, devUrl (+11 more)

### Community 87 - "auth/refresh.rs"
Cohesion: 0.15
Nodes (13): Credential, purge(), PURGE_STATEMENTS, remember_deleted_credentials(), token_hash(), clear_response(), Current, Receipt (+5 more)

### Community 88 - "lrc/tests.rs"
Cohesion: 0.13
Nodes (21): cache_respects_recording_metadata_and_both_license_policies(), current_line(), parse_lrc(), parse_milliseconds(), parse_offset_tag(), parse_offset_value(), parse_timestamp_ms(), parse_timestamped() (+13 more)

### Community 89 - "tests/admin_backups.rs"
Cohesion: 0.26
Nodes (12): backup_routes_reject_anonymous_callers_and_plain_users(), create_backup_queues_worker_job_and_replays_same_key(), list_backups_pages_and_rejects_bad_queries(), call_key(), create_user(), finish_backup(), login(), owner_token() (+4 more)

### Community 90 - "tests/admin_jobs.rs"
Cohesion: 0.28
Nodes (12): call_key(), create_user(), enqueue_coalesces_by_kind_scope_and_slot(), enqueue_replay_and_validation(), job_routes_reject_anonymous_callers_and_plain_users(), login(), list_filters_pages_and_rejects_bad_queries(), retry_requeues_jobs_and_reports_missing_ones() (+4 more)

### Community 91 - "restore_apply.rs"
Cohesion: 0.11
Nodes (31): apply_pending_restore(), backups_dir(), Candidate, guard_snapshot(), GuardRow, inspect_file(), audit_restore(), mark_job() (+23 more)

### Community 92 - "DECISIONS.md"
Cohesion: 0.24
Nodes (6): Архитектурные решения MeowWave, Аудиоэмбеддинги MeowWave, Итог исследования и спецификации MeowWave, Служебный отчёт о лицензиях MeowWave, Служебная карта обнаруженных провайдеров, План реализации MeowWave

### Community 93 - "E2E Testing Patterns"
Cohesion: 0.11
Nodes (17): Artifact Management, CI/CD Integration, Common Causes & Fixes, E2E Testing Patterns, Financial / Critical Flow Testing, Flaky Test Patterns, Identify Flakiness, Page Object Model (POM) (+9 more)

### Community 94 - "now_ms"
Cohesion: 0.23
Nodes (17): admin_session(), check_plan(), commit(), Confirmation, confirmation(), counts(), load_plan(), Plan (+9 more)

### Community 95 - "apply"
Cohesion: 0.16
Nodes (10): apply(), Collection, Album, Artist, SavedOutcome, Applied, Conflict, Duplicate (+2 more)

### Community 96 - "next.rs"
Cohesion: 0.24
Nodes (4): StreamNext, next_batch(), find_stream_receipt(), persist_batch()

### Community 97 - "tests/imports.rs"
Cohesion: 0.33
Nodes (12): expired_previews_are_rejected_and_previews_are_isolated_by_owner(), get_json(), import_preview_matches_confirm_and_replays_idempotently(), login(), PASSWORD, post_json(), preview_body(), preview_validation_and_unknown_recording_resolution_fail() (+4 more)

### Community 98 - "E2E Testing Patterns"
Cohesion: 0.11
Nodes (17): Artifact Management, CI/CD Integration, Common Causes & Fixes, E2E Testing Patterns, Financial / Critical Flow Testing, Flaky Test Patterns, Identify Flakiness, Page Object Model (POM) (+9 more)

### Community 99 - "AccountPage.vue"
Cohesion: 0.08
Nodes (21): updateLibrary, conflicts, emit, failed, load(), props, resolve(), resolving (+13 more)

### Community 100 - "tests/invites.rs"
Cohesion: 0.28
Nodes (14): auth_router(), router(), a_registration_conflict_preserves_the_invite_and_creates_no_partial_account(), administrator_issues_an_invite_once_and_can_retry_with_the_same_key(), concurrent_registration_consumes_the_invite_once(), expired_and_revoked_invites_do_not_create_accounts(), invite_issuance_requires_an_active_administrator(), issue() (+6 more)

### Community 101 - "docs/README.md"
Cohesion: 0.11
Nodes (10): Микс дня MeowWave, MeowWave Desktop, Frontend-архитектура MeowWave, Структура репозитория MeowWave, Документация MeowWave, Музыкальный профиль MeowWave, Идентификация записей MeowWave, Десктопный интерфейс MeowWave (+2 more)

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

### Community 106 - "playlists/cache.rs"
Cohesion: 0.19
Nodes (14): decode(), items(), list(), load_items(), load_list(), LocalPage, OrderEdit, pending_items() (+6 more)

### Community 107 - "vault.rs"
Cohesion: 0.07
Nodes (36): server_url(), valid_token(), recent_and_liked_recordings_use_the_verified_local_snapshot(), link_survives_restart_and_is_private_to_the_offline_profile(), expired_grant_does_not_end_local_session(), forged_signature_is_rejected(), offline_grant_checks_pin_subject_device_and_signature(), revocation_takes_the_grant_and_blocks_access() (+28 more)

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
Cohesion: 0.24
Nodes (4): create_initial_admin(), main(), serve(), shutdown_signal()

### Community 113 - "deserialize"
Cohesion: 0.11
Nodes (15): native_runtime(), RuntimeInfo, LyricsFormat, Lrc, Plain, LyricsLine, LyricsQuery, LyricsText (+7 more)

### Community 114 - "conflicts/rename.rs"
Cohesion: 0.09
Nodes (20): playlist_removal_conflicts(), read_conflicts(), RemovalConflict, resolve(), resolve_playlist_removal(), playlist_rename_conflicts(), read_rename_conflicts(), RenameConflict (+12 more)

### Community 115 - "duration"
Cohesion: 0.16
Nodes (9): Bucket, Limiter, Limiter<K>, LoginAttempts, MAX_BUCKETS, empty_pool(), make_candidate(), score_changes_predictably_with_vector() (+1 more)

### Community 116 - "seeds.rs"
Cohesion: 0.19
Nodes (12): RADIO_SEEDS_PER_KIND, SEED_HALF_LIFE_DAYS, SEED_LONG_DAYS, SEED_RECENT_DAYS, rebuild_daily_carousels(), refresh_radio_seeds(), artist_score(), ArtistSignals (+4 more)

### Community 117 - "password_change.rs"
Cohesion: 0.17
Nodes (9): get(), readiness_requires_sqlite_while_liveness_only_requires_the_process(), call(), login(), must_change_password_status_limits_access_and_clears_after_the_change(), owner_changes_the_password_after_checking_the_current_one(), PASSWORD, REPLACEMENT (+1 more)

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
Cohesion: 0.36
Nodes (7): event(), login(), PASSWORD, protected(), recent_entities_group_playback_contexts_and_page_by_recency(), setup(), sync_push()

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
Cohesion: 0.12
Nodes (14): Windows, Внешний поиск: первый Windows-срез, Загрузки и офлайн, Клиент MeowWave, Подключение к серверу, Сохранение найденной записи, MeowWave Server, Запуск серверного прототипа (+6 more)

### Community 136 - "managed.rs"
Cohesion: 0.07
Nodes (10): account_device(), installation_id(), installation_survives_reopen_and_device_is_scoped_to_account_and_server(), read_id(), detects_changed_and_empty_files(), digest(), LIMIT, OFFLINE_TTL_SECONDS (+2 more)

### Community 137 - "seal"
Cohesion: 0.13
Nodes (8): seal(), CollectionRow, list_collection_items(), list_collections(), Recommendations, CollectionPage, decode_cursor(), list_radios()

### Community 138 - "TESTS.md — Test Assets and Required Test Points"
Cohesion: 0.17
Nodes (11): 1. Test Entry Points, 2. Test Asset Map, 3. Cross-Boundary Contract Evidence, 4. Required Test Points, 5. Manual Verification Exits, 6. Current Gaps and Actions, 7. Maintenance Triggers, TEST-API-001 — Cross-Boundary Interface Contract (+3 more)

### Community 139 - "checks.yml"
Cohesion: 0.14
Nodes (13): concurrency, cancel-in-progress, group, env, RUST_VERSION, name, on, pull_request (+5 more)

### Community 140 - "BUSINESS_RULES.md"
Cohesion: 0.14
Nodes (8): graphify, MeowWave, Критерии приёмки MeowWave, Инструкции для разработки MeowWave, Размер исходных файлов, Бизнес-правила MeowWave, Импорт коллекций MeowWave, Стратегия тестирования MeowWave

### Community 141 - "compilerOptions"
Cohesion: 0.18
Nodes (10): compilerOptions, lib, module, moduleResolution, noEmit, skipLibCheck, strict, target (+2 more)

### Community 142 - "Json"
Cohesion: 0.17
Nodes (8): Json, health_router(), healthy(), readiness(), batch_json(), item_json(), page(), response()

### Community 143 - "ensure_runs"
Cohesion: 0.16
Nodes (7): ensure_runs(), SLOT_HOUR_MS, CollectionKind, DailyMix, Thematic, WeeklyReleases, weekly_slot()

### Community 144 - "sources.rs"
Cohesion: 0.17
Nodes (8): list(), lookup(), LookupQuery, Matches, Page, Source, SourceInput, SourceMatch

### Community 145 - "ContextKind"
Cohesion: 0.20
Nodes (10): ContextKind, Album, Mix, Playlist, Queue, Radio, Thematic, Track (+2 more)

### Community 146 - "ExternalSearchPanel.vue"
Cohesion: 0.10
Nodes (20): artist, authorized, emit, error, loading, lookupFailed, matchedCount, props (+12 more)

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
Cohesion: 0.17
Nodes (8): Каталог функций MeowWave, MeowWave, Требования MeowWave, Карта интерфейсов, Метод и границы, Механизмы и доказательства, Противоречия и решения, Служебный отчёт исследования MeowWave

### Community 180 - "interface"
Cohesion: 0.29
Nodes (6): interface, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 181 - "resolve_track"
Cohesion: 0.24
Nodes (13): resolve_track(), search_key(), ImportItem, CANDIDATE_LIMIT, fingerprint(), match_item(), MatchOutcome, REPORTED_CANDIDATES (+5 more)

### Community 182 - "interface"
Cohesion: 0.29
Nodes (6): interface, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 183 - "Status"
Cohesion: 0.33
Nodes (6): Status, Applied, Blocked, Conflict, Duplicate, Rejected

### Community 184 - "Ход реализации"
Cohesion: 0.29
Nodes (6): Блокирующие проблемы, Корректировка MW-03–MW-05 после ревью, Результаты проверок, Следующий шаг, Текущее состояние, Ход реализации

### Community 185 - "schema.d.ts"
Cohesion: 0.33
Nodes (5): components, $defs, operations, paths, webhooks

### Community 186 - "REGRESSION.md — Module Regression Ledger"
Cohesion: 0.40
Nodes (4): Module 01 — Data Ingestion, Module 02 — Cleaning, Module 04 — Temporary Utility, REGRESSION.md — Module Regression Ledger

### Community 187 - "open_database"
Cohesion: 0.28
Nodes (14): base_version(), conflict_review_preserves_intent_and_retries_with_a_new_key(), DesiredLike, enqueue(), insert(), like_conflicts(), LikeConflict, read_conflicts() (+6 more)

### Community 188 - "youtube.rs"
Cohesion: 0.08
Nodes (27): DiscoveryService, ExternalTrack, MusicError, AuthRequired, DiscoveryBusy, InvalidQuery, ProviderFailed, ProviderTimeout (+19 more)

### Community 189 - "REGRESSION.md — Module Regression Ledger"
Cohesion: 0.40
Nodes (4): Module 01 — Data Ingestion, Module 02 — Cleaning, Module 04 — Temporary Utility, REGRESSION.md — Module Regression Ledger

### Community 190 - "ServerConfig"
Cohesion: 0.32
Nodes (15): ServerConfig, claim(), EMBEDDING_JOB_KIND, enqueue(), process(), reconcile_cached(), slot(), cache_hit_avoids_audio_and_failure_does_not_publish() (+7 more)

### Community 198 - "slot_hour_ms"
Cohesion: 0.23
Nodes (22): daily_slot(), slot_hour_ms(), clock(), poll(), aggregate_queue_follows_the_dirty_day_marks(), poll_recomputes_dirty_days_from_the_source_events(), exhausted_backup_attempts_close_job_and_row_together(), poll_creates_a_verified_backup_snapshot() (+14 more)

### Community 199 - "ImportSource"
Cohesion: 0.15
Nodes (10): ImportSource, Csv, LocalFiles, M3u, M3u8, Manual, .NAMES, Spotify (+2 more)

### Community 200 - "ProviderPolicy"
Cohesion: 0.17
Nodes (7): CachePolicy, Permanent, Ttl, LyricsProvider, ProviderCapabilities, ProviderPolicy, ResolvedLyrics

### Community 201 - "AudioError"
Cohesion: 0.11
Nodes (24): AudioError, AudioFormatUnsupported, AudioLinkStorageUnavailable, AudioPlaybackFailed, AudioProfileUnavailable, AudioUnavailable, DownloadBusy, DownloadCanceled (+16 more)

### Community 202 - "Kind"
Cohesion: 0.20
Nodes (10): Kind, Checkpoint, Error, Finish, Interrupted, Pause, Resume, Seek (+2 more)

### Community 203 - "ConfigError"
Cohesion: 0.43
Nodes (4): ConfigError, Invalid, Missing, parse_env()

### Community 204 - "scheduler/mod.rs"
Cohesion: 0.18
Nodes (4): BACKUP_JOB_KIND, POLL, RESTORE_JOB_KIND, run_snapshot_jobs()

### Community 205 - "PlaylistCreationConflicts.vue"
Cohesion: 0.07
Nodes (33): conflicts, emit, failed, load(), props, resolve(), resolving, { t } (+25 more)

### Community 206 - "confirm"
Cohesion: 0.14
Nodes (7): confirm(), link(), publish(), applied_snapshot(), preview_row(), PreviewRow, PreviouslyApplied

### Community 207 - "useAccountSession.ts"
Cohesion: 0.13
Nodes (26): isQueueItem(), QueueItem, readQueue(), usePlaybackQueue(), add(), move(), remove(), save() (+18 more)

### Community 208 - "bootstrap_admin"
Cohesion: 0.23
Nodes (5): audit_failure_rolls_back_the_administrator(), concurrent_bootstrap_attempts_on_the_same_file_create_one_admin(), count(), PASSWORD, stores_only_a_verifiable_hash_and_records_the_creation()

### Community 209 - "service.rs"
Cohesion: 0.17
Nodes (5): Budget, INTERVAL, LyricsService, RESPONSE_LIMIT, WINDOW

### Community 210 - "vue"
Cohesion: 0.32
Nodes (13): android, enter(), mount, mountApp(), recording, signIn(), submit(), unmountApp() (+5 more)

### Community 211 - "create_preview"
Cohesion: 0.17
Nodes (6): hex_digest(), Imports, create_preview(), read_preview(), PreviewInput, response()

### Community 212 - "external.rs"
Cohesion: 0.27
Nodes (10): lookup_music_sources(), Matches, Publication, publish_external_recording(), resolve_source(), ResolvedSource, Source, SourceInput (+2 more)

### Community 213 - "LyricsError"
Cohesion: 0.29
Nodes (10): lyrics_offline_cache(), lyrics_resolve(), NativeLyricsResponse, resolve(), LyricsError, LyricsCacheExpired, LyricsFormatUnsupported, LyricsLicenseDenied (+2 more)

### Community 214 - "lrclib.rs"
Cohesion: 0.28
Nodes (6): LrclibAdapter, match_distance(), normalized(), Track, track_text(), validate_query()

### Community 215 - "update_schedule"
Cohesion: 0.22
Nodes (7): get_schedule(), hhmm(), schedule_json(), timezone(), update_schedule(), ScheduleInput, ScheduleRow

### Community 216 - "recommendations/models.rs"
Cohesion: 0.18
Nodes (9): PageQuery, SeedKind, Artist, Recording, StreamCreate, StreamKind, Radio, Wave (+1 more)

### Community 217 - "lyrics/cache.rs"
Cohesion: 0.35
Nodes (7): Entry, LOCALE, now_ms(), read(), VERSION, write(), LicensePolicy

### Community 218 - "insert_run"
Cohesion: 0.31
Nodes (4): has_run(), insert_run(), ISSUANCE_RETENTION_DAYS, record_issuances()

### Community 219 - "provider/tests.rs"
Cohesion: 0.36
Nodes (8): disabled_provider_never_fetches(), external_id_search_takes_precedence(), license_denied_blocks_display(), lrc_preferred_over_plain(), offline_read_requires_license_cache_and_offline(), permanent_cache_never_expires(), provider(), ttl_cache_expires_at_threshold()

### Community 220 - "embedding_scoring.rs"
Cohesion: 0.38
Nodes (7): EMBEDDING_BLOCK, apply(), cosine(), cosine_has_correct_geometry(), decode(), load_block(), sql_loader_is_bounded_and_only_reads_requested_ids()

### Community 221 - "uses"
Cohesion: 0.24
Nodes (10): steps, runs-on, steps, timeout-minutes, steps, RUSTUP_TOOLCHAIN, client-lint, env (+2 more)

### Community 222 - "lyrics_profile.rs"
Cohesion: 0.36
Nodes (3): LyricsProfile, LyricsProfile<'a>, LyricsScope

### Community 223 - "lrclib/tests.rs"
Cohesion: 0.39
Nodes (6): ambiguous_tracks_and_invalid_requests_are_not_accepted(), disabled_gate_precedes_request_construction(), external_id_requires_same_id_and_metadata_and_falls_back_to_plain(), fixture(), query(), search_decodes_array_and_rejects_wrong_metadata()

### Community 224 - "DEPLOYMENT.md"
Cohesion: 0.22
Nodes (4): Развёртывание MeowWave, Планировщик MeowWave, Безопасность MeowWave, MeowWave Server

### Community 225 - "ItemState"
Cohesion: 0.25
Nodes (6): ItemState, Duplicate, Exact, Probable, Unavailable, Unmatched

### Community 227 - "PlaybackState"
Cohesion: 0.29
Nodes (7): PlaybackState, Ended, Error, Idle, Loading, Paused, Playing

### Community 228 - "Current"
Cohesion: 0.29
Nodes (6): Current, Availability, Like, Playlist, Preferences, Saved

### Community 229 - "refresh"
Cohesion: 0.29
Nodes (7): revoked_device_returns_session_expired_error(), rotation_preserves_previous_grant_verification(), an_old_token_reuse_revokes_only_its_family(), natural_refresh_expiry_is_distinct_from_confirmed_revocation(), refresh_rolls_back_on_storage_failure_and_rejects_late_retries(), refresh_rotates_once_and_replays_the_response_after_restart(), refresh()

### Community 230 - "jobs"
Cohesion: 0.29
Nodes (7): runs-on, timeout-minutes, runs-on, timeout-minutes, jobs, api-contract, client-tauri-build

### Community 231 - "DOWNLOADS.md"
Cohesion: 0.33
Nodes (4): Загрузки MeowWave, Реализованный Windows-срез AUDIO-02, Локальное хранение и очистка MeowWave, Реализованный Windows-срез STORAGE-01

### Community 232 - "UI_GUIDELINES.md"
Cohesion: 0.40
Nodes (3): Дизайн MeowWave, Темы по референсам, UI-kit MeowWave

### Community 233 - "steps"
Cohesion: 0.40
Nodes (5): runs-on, steps, timeout-minutes, client-rust, if

### Community 234 - "run"
Cohesion: 0.40
Nodes (5): runs-on, steps, timeout-minutes, file-length, run

### Community 235 - "with"
Cohesion: 0.40
Nodes (5): with, cache, cache-dependency-path, node-version, persist-credentials

### Community 236 - "Открытые вопросы MeowWave"
Cohesion: 0.50
Nodes (4): Открытые вопросы MeowWave, Технические задачи аудиоэмбеддингов (не блокируют реализацию), Технические задачи удалённого доступа (не блокируют разработку бэкенда), Технические задачи условий внешних API (не блокируют реализацию)

### Community 237 - "steps"
Cohesion: 0.50
Nodes (4): runs-on, steps, timeout-minutes, client-tests

### Community 238 - "steps"
Cohesion: 0.50
Nodes (4): runs-on, steps, timeout-minutes, client-types

## Knowledge Gaps
- **280 isolated node(s):** `meowwave-client`, `AudioUnavailable`, `ExternalProviderUnavailable`, `ExternalAudioUnavailable`, `ExternalPermissionRequired` (+275 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 1934 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **15 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `vue` connect `vue` to `client/package.json`, `AccountDevices.vue`, `AccountPage.vue`, `i18n/index.ts`, `platform/index.ts`, `App.vue`, `vue`, `parsers.ts`, `useAccountSession.ts`, `PlaylistCreationConflicts.vue`, `WorkspacePage.vue`, `ExternalSearchPanel.vue`, `LyricsPanel.vue`, `PlaylistTracks.vue`?**
  _High betweenness centrality (0.065) - this node is a cross-community bridge._
- **Are the 44 inferred relationships involving `AuthFailure` (e.g. with `create_user()` and `reset_password()`) actually correct?**
  _`AuthFailure` has 44 INFERRED edges - model-reasoned connections that need verification._
- **What connects `meowwave-client`, `AudioUnavailable`, `ExternalProviderUnavailable` to the rest of the system?**
  _280 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `user_id` be split into smaller, more focused modules?**
  _Cohesion score 0.10007610350076103 - nodes in this community are weakly interconnected._
- **Why does `AuthFailure` connect `AuthFailure` to `managed.rs`, `seal`, `admin.rs`, `sources.rs`, `auth/login.rs`, `src/imports.rs`, `local_peer`, `push.rs`, `config.rs`, `src/catalog.rs`, `src/playlists.rs`, `json`, `sync/snapshots.rs`, `pipeline.rs`, `sync.rs`, `registration.rs`, `auth/admin_backups.rs`, `list`, `local_peer`, `auth/preferences.rs`, `embeddings.rs`, `resolve_track`, `search.rs`, `require_active`, `seal`, `collection.rs`, `proposals.rs`, `stats.rs`, `sync/availability.rs`, `confirm`, `create_preview`, `auth/refresh.rs`, `update_schedule`, `embedding_scoring.rs`, `now_ms`, `apply`, `next.rs`, `deserialize`?**
  _High betweenness centrality (0.050) - this node is a cross-community bridge._
- **Are the 5 inferred relationships involving `AuthError` (e.g. with `apply()` and `storage_error()`) actually correct?**
  _`AuthError` has 5 INFERRED edges - model-reasoned connections that need verification._
- **Should `scheduler/queue.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.13118279569892474 - nodes in this community are weakly interconnected._