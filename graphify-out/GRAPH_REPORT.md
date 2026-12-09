# Graph Report - MeowWave  (2026-12-09)

## Corpus Check
- 591 files · ~302,356 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 10 file(s) not represented in the graph (top: (none) 5, .scss 3, .ico 1)

## Summary
- 5519 nodes · 13364 edges · 252 communities (235 shown, 17 thin omitted)
- Extraction: 89% EXTRACTED · 11% INFERRED · 0% AMBIGUOUS · INFERRED: 1420 edges (avg confidence: 0.81)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `ff2954c5`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- user_id
- scheduler/queue.rs
- client/package.json
- platform/index.ts
- sync_snapshot.rs
- AuthClient
- outbox/mod.rs
- src-tauri/src/auth.rs
- LocalPlayer.vue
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
- ExternalSearchPanel.vue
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
- server/src/lib.rs
- src/catalog.rs
- src/playlists.rs
- json
- metadata.rs
- auth/catalog.rs
- sync/snapshots.rs
- pipeline.rs
- sync.rs
- CatalogResults.vue
- deserialize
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
- idempotency_key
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
- docs/README.md
- me_collections.rs
- src/catalog/artwork.rs
- Domain Context and Decision Handoff
- restore_apply.rs
- audio/windows.rs
- LikeConflicts.vue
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
- TRACEABILITY.md
- E2E Testing Patterns
- now_ms
- apply
- next.rs
- tests/imports.rs
- E2E Testing Patterns
- AccountPage.vue
- tests/invites.rs
- AudioService
- Documentation Governance Router
- Test Collaboration Governance
- Documentation Governance Router
- Test Collaboration Governance
- ytdlp.rs
- local_audio.rs
- listening/daily.rs
- Documentation Lookup (Context7)
- Verification Loop Skill
- collection_files.rs
- auth/catalog/artwork.rs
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
- auth/offline_grant.rs
- collections/handlers.rs
- TESTS.md — Test Assets and Required Test Points
- checks.yml
- AGENTS.md
- compilerOptions
- IntoResponse
- playlists/cache.rs
- sources.rs
- ContextKind
- AudioError
- update_schedule
- sha256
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
- PRODUCT.md
- interface
- conflicts/rename.rs
- interface
- auth_router
- CATALOG_STORAGE_PLAN.md
- schema.d.ts
- REGRESSION.md — Module Regression Ledger
- Request
- seal
- REGRESSION.md — Module Regression Ledger
- ServerConfig
- meowwave-client
- meowwave-server
- slot_hour_ms
- ImportSource
- ProviderPolicy
- downloads.rs
- Kind
- ConfigError
- scheduler/mod.rs
- PlaylistCreationConflicts.vue
- confirm
- useAccountSession.ts
- registration.rs
- service.rs
- vue
- SHARED_STORAGE.md
- path
- useLibrarySync
- lrclib.rs
- create_preview
- recommendations/models.rs
- auth/likes.rs
- insert_run
- provider/tests.rs
- DownloadsPanel.vue
- uses
- lyrics_profile.rs
- lrclib/tests.rs
- list
- list_recent
- check-file-length.py
- audio.rs
- Current
- metadata_api.rs
- jobs
- DOWNLOADS.md
- UI_GUIDELINES.md
- steps
- run
- with
- Открытые вопросы MeowWave
- steps
- steps
- resolve_track
- DEPLOYMENT.md
- ItemState
- tests/fixtures.rs
- release_sync.rs
- Status
- ARCHITECTURE.md
- Служебный отчёт исследования MeowWave
- Архитектурные решения MeowWave
- Музыкальные метаданные MeowWave

## God Nodes (most connected - your core abstractions)
1. `AuthFailure` - 276 edges
2. `AuthError` - 193 edges
3. `AuthClient` - 121 edges
4. `local_peer()` - 103 edges
5. `now_ms()` - 93 edges
6. `AudioError` - 80 edges
7. `require_active()` - 70 edges
8. `AuthState` - 57 edges
9. `auth_router()` - 56 edges
10. `Session` - 49 edges

## Surprising Connections (you probably didn't know these)
- `API MeowWave` --references--> `Artist`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/catalog.ts
- `Корректировка MW-03–MW-05 после ревью` --references--> `send()`  [EXTRACTED]
  docs/IMPLEMENTATION_PROGRESS.md → apps/client/src-tauri/src/auth/api.rs
- `API MeowWave` --references--> `Playlist`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/playlists.ts
- `API MeowWave` --references--> `PlaylistItem`  [INFERRED]
  docs/API.md → apps/client/src/shared/platform/playlists.ts
- `Музыкальные источники MeowWave` --references--> `LyricsProvider`  [INFERRED]
  docs/MUSIC_PROVIDERS.md → apps/client/src/features/lyrics/model/types.ts

## Import Cycles
- 1-file cycle: `apps/client/src-tauri/src/auth.rs -> apps/client/src-tauri/src/auth.rs`
- 2-file cycle: `apps/client/src-tauri/src/audio/windows.rs -> apps/client/src-tauri/src/audio/windows/engine.rs -> apps/client/src-tauri/src/audio/windows.rs`
- 2-file cycle: `apps/client/src-tauri/src/audio.rs -> apps/client/src-tauri/src/audio/windows.rs -> apps/client/src-tauri/src/audio.rs`
- 2-file cycle: `apps/client/src-tauri/src/auth.rs -> apps/client/src-tauri/src/auth/api.rs -> apps/client/src-tauri/src/auth.rs`
- 2-file cycle: `apps/client/src-tauri/src/auth/local_audio/retention.rs -> apps/client/src-tauri/src/auth/local_audio/retention/quarantine.rs -> apps/client/src-tauri/src/auth/local_audio/retention.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/login/failure.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/password.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/preferences.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/login.rs -> apps/server/src/auth/session.rs -> apps/server/src/auth/login.rs`
- 2-file cycle: `apps/server/src/auth/admin.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin.rs`
- 2-file cycle: `apps/server/src/auth/admin.rs -> apps/server/src/auth/admin/accounts.rs -> apps/server/src/auth/admin.rs`
- 2-file cycle: `apps/server/src/auth/admin_backups.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_backups.rs`
- 2-file cycle: `apps/server/src/auth/admin_backups.rs -> apps/server/src/auth/admin_backups/restore_plans.rs -> apps/server/src/auth/admin_backups.rs`
- 2-file cycle: `apps/server/src/auth/admin_delete.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_delete.rs`
- 2-file cycle: `apps/server/src/auth/admin_jobs.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/admin_jobs.rs`
- 2-file cycle: `apps/server/src/auth/admin_jobs.rs -> apps/server/src/auth/admin_jobs/schedule.rs -> apps/server/src/auth/admin_jobs.rs`
- 2-file cycle: `apps/server/src/auth/invites.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth/invites.rs`
- 2-file cycle: `apps/server/src/auth.rs -> apps/server/src/auth/login.rs -> apps/server/src/auth.rs`
- 2-file cycle: `apps/server/src/auth.rs -> apps/server/src/auth/session.rs -> apps/server/src/auth.rs`
- 2-file cycle: `apps/server/src/imports.rs -> apps/server/src/imports/preview.rs -> apps/server/src/imports.rs`

## Communities (252 total, 17 thin omitted)

### Community 0 - "user_id"
Cohesion: 0.10
Nodes (51): availability_filters_the_pool(), collections_are_published_once_and_paginated(), compatible_vectors_are_exposed_for_both_recordings(), embedding_scoring_source_visible_with_vectors(), hex_blob(), MODEL_DIM, MODEL_ID, MODEL_VERSION (+43 more)

### Community 1 - "scheduler/queue.rs"
Cohesion: 0.10
Nodes (24): AGGREGATE_ERROR, AGGREGATE_JOB_KIND, BATCH, enqueue(), process(), recompute_day(), BACKUP_ERROR, backup_file() (+16 more)

### Community 2 - "client/package.json"
Cohesion: 0.05
Nodes (53): dependencies, @fontsource-variable/literata@^5.3.0, @fontsource-variable/manrope@^5.3.0, @fontsource-variable/roboto-condensed@^5.3.0, @tauri-apps/api@^2.0.0, vue@^3.5.0, vue-i18n@^11.0.0, devDependencies (+45 more)

### Community 3 - "platform/index.ts"
Cohesion: 0.07
Nodes (51): @meowwave/api-client@file:../../packages/api-client, usePlaylists(), create(), load(), remove(), send(), useCatalog(), load() (+43 more)

### Community 4 - "sync_snapshot.rs"
Cohesion: 0.07
Nodes (31): Cache, MAX_PAYLOAD_BYTES, MAX_ROWS, MIGRATIONS, PAGE_SIZE, PATH, apply(), Change (+23 more)

### Community 5 - "AuthClient"
Cohesion: 0.13
Nodes (34): AuthClient, can_fallback(), is_local(), create_playlist(), InsertAction, Insert, ItemsPage, PAGE_SIZE (+26 more)

### Community 6 - "outbox/mod.rs"
Cohesion: 0.07
Nodes (33): acknowledge(), acknowledge_listening(), prune_confirmed(), encode_batch(), enqueue(), insert(), move_item(), remove() (+25 more)

### Community 7 - "src-tauri/src/auth.rs"
Cohesion: 0.05
Nodes (62): allow_new_session(), bounded_body(), endpoint(), RESPONSE_LIMIT, retry_after(), send(), send_empty(), send_json() (+54 more)

### Community 8 - "LocalPlayer.vue"
Cohesion: 0.05
Nodes (33): openAudioFile(), startDownload(), activeRecording, apply(), busy, changePosition(), changeVolume(), downloadError (+25 more)

### Community 9 - "taste.rs"
Cohesion: 0.10
Nodes (41): build_horizon(), calculate(), CONFIG_VERSION, DailySignal, DAY_MS, fresh_snapshot(), get_profile(), Horizon (+33 more)

### Community 10 - "App.vue"
Cohesion: 0.06
Nodes (22): libraryRevision, { locale, t }, nativeApp, navigate(), readSection(), section, session, syncSection() (+14 more)

### Community 11 - "admin.rs"
Cohesion: 0.08
Nodes (30): create_user(), reset_password(), update_user(), AccountStatus, Active, Blocked, AccountUpdate, audit() (+22 more)

### Community 12 - "Security Checklist"
Cohesion: 0.04
Nodes (48): 10. Dependency Security, 1. Secrets Management, 2. Input Validation, 3. SQL Injection Prevention, 4. Authentication & Authorization, 5. XSS Prevention, 6. CSRF Protection, 7. Rate Limiting (+40 more)

### Community 13 - "Security Checklist"
Cohesion: 0.04
Nodes (48): 10. Dependency Security, 1. Secrets Management, 2. Input Validation, 3. SQL Injection Prevention, 4. Authentication & Authorization, 5. XSS Prevention, 6. CSRF Protection, 7. Rate Limiting (+40 more)

### Community 14 - "parsers.ts"
Cohesion: 0.10
Nodes (37): matchKey(), normalizeText(), baseName(), CSV_HEADER_ALIASES, decodeCollectionText(), detectFormat(), isAbsoluteLocation(), JsonRecordShape (+29 more)

### Community 15 - "WorkspacePage.vue"
Cohesion: 0.05
Nodes (29): WorkspaceSection, show(), { account, session, section, updateLibrary, libraryRevision }, addError, adding, emit, filterResults(), home() (+21 more)

### Community 16 - "Test-Driven Development Workflow"
Cohesion: 0.04
Nodes (45): 1. Tests BEFORE Code, 2. Coverage Requirements, 3. Test Types, API Integration Test Pattern, Best Practices, Bun Native Test Pattern (`bun:test`), CI/CD Integration, Common Testing Mistakes to Avoid (+37 more)

### Community 17 - "Test-Driven Development Workflow"
Cohesion: 0.04
Nodes (45): 1. Tests BEFORE Code, 2. Coverage Requirements, 3. Test Types, API Integration Test Pattern, Best Practices, Bun Native Test Pattern (`bun:test`), CI/CD Integration, Common Testing Mistakes to Avoid (+37 more)

### Community 18 - "auth/login.rs"
Cohesion: 0.08
Nodes (16): AccountRow, ACCESS_TTL_MS, Account, AuthState, Device, IssuedSession, local_peer(), Login (+8 more)

### Community 19 - ".agents/skills/docs-governance/scripts/audit-docs.py"
Cohesion: 0.14
Nodes (37): adr_identifier(), apply_custom_roles(), check_adr(), check_adr_lifecycle(), check_artifacts(), check_context(), check_derived_history_index(), check_log() (+29 more)

### Community 20 - "src/imports.rs"
Cohesion: 0.14
Nodes (11): ConfirmInput, ConfirmResult, Counts, ImportedLine, Imports, ItemRow, MAX_ITEMS, ORDER_GAP (+3 more)

### Community 21 - "ExternalSearchPanel.vue"
Cohesion: 0.07
Nodes (28): queueSearch(), tail, artist, currentProvider, emit, error, failedSources, loading (+20 more)

### Community 22 - "local_peer"
Cohesion: 0.12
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
Cohesion: 0.07
Nodes (33): cached, changesPending, cursor, deleteCard, deleteForm, deleteTrigger, description, edit() (+25 more)

### Community 32 - "catalog_embeddings.rs"
Cohesion: 0.14
Nodes (31): AURORA, author_id(), CANDIDATE_MODEL_ID, COMET, COMET_DUP, component(), contributor(), DISABLED_MODEL_ID (+23 more)

### Community 33 - "setup"
Cohesion: 0.10
Nodes (60): availability_reports_are_private_device_scoped_and_retry_safe(), availability_snapshot_recovers_each_device_and_resumes_ordered_pull(), external_source_identity_survives_repeated_publication(), publishes_metadata_once_and_keeps_conflicting_versions_separate(), rejects_inactive_and_invalid_proposals_and_rolls_back_partial_writes(), reads_the_shared_recording_catalog_and_follows_merged_ids(), searches_normalized_titles_credits_and_aliases(), lists_only_owned_devices_and_revokes_all_sessions_of_the_selected_device() (+52 more)

### Community 34 - "config.rs"
Cohesion: 0.10
Nodes (28): publish_daily(), publish_thematic(), publish_weekly(), DAILY_FAMILIAR, DAILY_FAMILIAR_PCT, DAILY_FRESH, PER_ARTIST, PER_ARTIST_RELAX (+20 more)

### Community 35 - "server/src/lib.rs"
Cohesion: 0.16
Nodes (4): MIGRATIONS, health_router(), healthy(), readiness()

### Community 36 - "src/catalog.rs"
Cohesion: 0.08
Nodes (21): Artist, Catalog, EMBEDDING_BODY_LIMIT, EMBEDDING_WINDOW, EMBEDDING_WRITES_PER_WINDOW, enqueue(), Pending, queue_is_idempotent_and_does_not_modify_recording() (+13 more)

### Community 37 - "src/playlists.rs"
Cohesion: 0.16
Nodes (16): apply_create(), apply_edit(), create(), get_playlist(), Library, list(), ListQuery, Page (+8 more)

### Community 38 - "json"
Cohesion: 0.17
Nodes (5): change_password(), PasswordChange, RecentEntity, evidence(), respects_all_protection_reasons_and_invalidates_stale_evidence()

### Community 39 - "metadata.rs"
Cohesion: 0.05
Nodes (60): process(), artist(), date(), evidence(), existing(), identify(), import(), Kind (+52 more)

### Community 40 - "auth/catalog.rs"
Cohesion: 0.11
Nodes (31): Artist, attach_local_info(), cached_recordings(), catalog_page(), CATALOG_RESPONSE_LIMIT, CatalogEntry, Artist, Recording (+23 more)

### Community 41 - "sync/snapshots.rs"
Cohesion: 0.11
Nodes (15): SELECT_TRACK, SELECT_PLAYLIST, collect(), create(), Entry, INSERT_BATCH, LIFETIME_MS, MAX_ACTIVE (+7 more)

### Community 42 - "pipeline.rs"
Cohesion: 0.07
Nodes (36): ARTIST_POOL_LIMIT, balanced_sources(), balances_sources_without_spending_budget_on_duplicates(), build_pool(), CHUNK, HorizonSlice, ProfileJson, RecordingRow (+28 more)

### Community 43 - "sync.rs"
Cohesion: 0.11
Nodes (14): Change, Cursor, Page, page_limit(), PageQuery, Payload, pull(), pull_context() (+6 more)

### Community 44 - "CatalogResults.vue"
Cohesion: 0.03
Nodes (57): @lucide/vue@^1.87.0, artwork, props, reportState, { t, locale }, versions, confirmation, invite (+49 more)

### Community 45 - "deserialize"
Cohesion: 0.11
Nodes (14): enqueue(), FileState, Available, Missing, Removed, Report, native_runtime(), RuntimeInfo (+6 more)

### Community 46 - "auth/admin_backups.rs"
Cohesion: 0.11
Nodes (16): BACKUP_COLUMNS, backup_filename(), backup_json(), BackupRow, backups_dir(), BackupsQuery, create_backup(), hash_backup() (+8 more)

### Community 47 - "path"
Cohesion: 0.11
Nodes (20): main(), open_database(), sqlite_options(), audit_failure_rolls_back_the_administrator(), concurrent_bootstrap_attempts_on_the_same_file_create_one_admin(), count(), PASSWORD, stores_only_a_verifiable_hash_and_records_the_creation() (+12 more)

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
Cohesion: 0.26
Nodes (6): Device, DeviceQuery, DeviceRow, list_devices(), revoke_device(), iso_time()

### Community 53 - "auth/preferences.rs"
Cohesion: 0.14
Nodes (15): apply(), get(), HistoryVisibility, Private, load(), Outcome, Applied, Conflict (+7 more)

### Community 54 - "embeddings.rs"
Cohesion: 0.14
Nodes (16): accepts_only_lowercase_hex_digests(), applied(), digest_matches_sha256_hex(), EmbeddingInput, EmbeddingWrite, input(), input_validation_covers_vector_bounds_and_provenance(), normalized_vector() (+8 more)

### Community 55 - "Engine"
Cohesion: 0.14
Nodes (8): Engine, playback(), Track, TrackEvent, Active, Ended, Failed, Unsupported

### Community 56 - "search.rs"
Cohesion: 0.12
Nodes (14): fts_query(), Hit, load_items(), search_catalog(), SearchItem, Artist, Recording, Release (+6 more)

### Community 57 - "require_active"
Cohesion: 0.19
Nodes (14): require_active(), decode_cursor(), encode_cursor(), get_artist(), get_release(), list_artist_releases(), list_release_recordings(), page_limit() (+6 more)

### Community 58 - "idempotency_key"
Cohesion: 0.14
Nodes (11): create_invite(), created(), MAX_TTL_SECONDS, NewInvite, Receipt, RETRY_WINDOW_MS, authenticate(), bearer_token() (+3 more)

### Community 59 - "DATABASE_SERVER.md"
Cohesion: 0.19
Nodes (8): Пользователи и авторизация MeowWave, Локальная база MeowWave, План расширения (ADR-23…25), План расширения (ADR-23…25, не текущая схема), Центральная база данных MeowWave, Офлайн-режим MeowWave, ADR-28: reconcile загрузок по лайкам, Синхронизация MeowWave

### Community 60 - "collection.rs"
Cohesion: 0.27
Nodes (11): Collections, list(), list_albums(), list_followed(), PageQuery, response(), router(), set() (+3 more)

### Community 61 - "catalog_releases.rs"
Cohesion: 0.16
Nodes (19): ARTIST_A, ARTIST_B, artist_and_release_details_follow_the_published_contract(), artist_releases_and_release_recordings_walk_keyset_pages(), cursors_never_cross_entities_or_users(), GROUP_ONE, ids(), login() (+11 more)

### Community 62 - "LyricsPanel.vue"
Cohesion: 0.08
Nodes (46): NativeLyricsResponse, readOfflineLyrics(), resolveLyrics(), ADR-0013, LyricsCachePolicy, LyricsErrorCode, LyricsFormat, LyricsLicensePolicy (+38 more)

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
Nodes (44): AuthFailure, AccountBlocked, AccountDeleted, ArtistNotFound, BackupNotFound, BackupNotRestorable, Conflict, Credentials (+36 more)

### Community 69 - "retention.rs"
Cohesion: 0.11
Nodes (25): AudioService, batch(), canonical_key(), CLOCK_TOLERANCE_MS, Entry, Evidence, has_pending(), local_now() (+17 more)

### Community 70 - "stats.rs"
Cohesion: 0.13
Nodes (12): day_label(), MAX_MS, counts_only_the_parts_of_intervals_inside_the_rolling_window(), Cursor, Dimension, Artist, Context, Recording (+4 more)

### Community 71 - "Machine Learning Engineering Workflow"
Cohesion: 0.09
Nodes (22): 1. Define the Prediction Contract, 2. Lock the Data Contract, 3. Build a Reproducible Pipeline, 4. Evaluate Before Promotion, 5. Package for Serving, 6. Operate the Model, Anti-Patterns, Core Workflow (+14 more)

### Community 72 - "sync/availability.rs"
Cohesion: 0.23
Nodes (13): apply(), Availability, FileState, Available, Missing, Removed, Outcome, Applied (+5 more)

### Community 73 - "docs/README.md"
Cohesion: 0.08
Nodes (14): Микс дня MeowWave, MeowWave Desktop, Frontend-архитектура MeowWave, Статистика прослушиваний MeowWave, Моя волна MeowWave, Структура репозитория MeowWave, Радиостанции MeowWave, Документация MeowWave (+6 more)

### Community 74 - "me_collections.rs"
Cohesion: 0.22
Nodes (15): ARTIST_A, GROUP_ONE, GROUP_SINGLE, GROUP_THREE, GROUP_TWO, login(), PASSWORD, protected() (+7 more)

### Community 75 - "src/catalog/artwork.rs"
Cohesion: 0.11
Nodes (24): ArtworkService, authorize(), Cached, cached(), DAY, digest_hex(), get_artwork(), Image (+16 more)

### Community 76 - "Domain Context and Decision Handoff"
Cohesion: 0.10
Nodes (18): Source and adaptation, ADR Handoff: Reuse the Existing Capability, Anti-Patterns, Attribution, Domain Context and Decision Handoff, Domain Context Artifact: Domain Language Only, Examples, How It Works (+10 more)

### Community 77 - "restore_apply.rs"
Cohesion: 0.26
Nodes (12): call_key(), committed_plan(), committed_restore_is_applied_on_restart_and_rotates_epoch(), create_user(), finish_backup(), login(), owner_token(), PASSWORD (+4 more)

### Community 78 - "audio/windows.rs"
Cohesion: 0.06
Nodes (3): pick_file(), select_file(), TICKS_PER_MS

### Community 79 - "LikeConflicts.vue"
Cohesion: 0.21
Nodes (11): conflicts, emit, failed, load(), props, resolve(), resolving, { t } (+3 more)

### Community 81 - "downloads/windows.rs"
Cohesion: 0.08
Nodes (36): hold_profile_scope(), lookup_music_sources(), Matches, profile_scope(), ProfileLease, ProfileScope, Publication, publish_external_recording() (+28 more)

### Community 82 - "listening.rs"
Cohesion: 0.20
Nodes (8): apply(), CLOCK_TOLERANCE_MS, Context, Event, apply(), backfill_playback_attempts(), LegacyEvent, Range

### Community 83 - "Domain Context and Decision Handoff"
Cohesion: 0.10
Nodes (18): Source and adaptation, ADR Handoff: Reuse the Existing Capability, Anti-Patterns, Attribution, Domain Context and Decision Handoff, Domain Context Artifact: Domain Language Only, Examples, How It Works (+10 more)

### Community 84 - "server"
Cohesion: 0.25
Nodes (8): server, os, runs-on, steps, strategy, timeout-minutes, fail-fast, matrix

### Community 85 - "offline.rs"
Cohesion: 0.19
Nodes (7): Claims, Grant, Grant<'a>, Header, Key, MAX_GRANT_BYTES, MAX_LIFETIME

### Community 86 - "tauri.conf.json"
Cohesion: 0.10
Nodes (19): minSdkVersion, app, security, windows, build, beforeBuildCommand, beforeDevCommand, devUrl (+11 more)

### Community 87 - "auth/refresh.rs"
Cohesion: 0.16
Nodes (12): Credential, purge(), PURGE_STATEMENTS, remember_deleted_credentials(), clear_response(), Current, Receipt, Refresh (+4 more)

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
Cohesion: 0.19
Nodes (19): apply_pending_restore(), backups_dir(), Candidate, guard_snapshot(), GuardRow, inspect_file(), audit_restore(), mark_job() (+11 more)

### Community 92 - "TRACEABILITY.md"
Cohesion: 0.12
Nodes (15): Критерии приёмки MeowWave, Инструкции для разработки MeowWave, Размер исходных файлов, Обложки и миниатюры (ADR-23/25), Первый серверный срез (проверяется), Бизнес-правила MeowWave, Импорт коллекций MeowWave, Итог исследования и спецификации MeowWave (+7 more)

### Community 93 - "E2E Testing Patterns"
Cohesion: 0.11
Nodes (17): Artifact Management, CI/CD Integration, Common Causes & Fixes, E2E Testing Patterns, Financial / Critical Flow Testing, Flaky Test Patterns, Identify Flakiness, Page Object Model (POM) (+9 more)

### Community 94 - "now_ms"
Cohesion: 0.23
Nodes (16): admin_session(), check_plan(), commit(), Confirmation, confirmation(), counts(), load_plan(), Plan (+8 more)

### Community 95 - "apply"
Cohesion: 0.16
Nodes (10): apply(), Collection, Album, Artist, SavedOutcome, Applied, Conflict, Duplicate (+2 more)

### Community 96 - "next.rs"
Cohesion: 0.23
Nodes (5): StreamNext, batch_state(), next_batch(), find_stream_receipt(), persist_batch()

### Community 97 - "tests/imports.rs"
Cohesion: 0.33
Nodes (12): expired_previews_are_rejected_and_previews_are_isolated_by_owner(), get_json(), import_preview_matches_confirm_and_replays_idempotently(), login(), PASSWORD, post_json(), preview_body(), preview_validation_and_unknown_recording_resolution_fail() (+4 more)

### Community 98 - "E2E Testing Patterns"
Cohesion: 0.11
Nodes (17): Artifact Management, CI/CD Integration, Common Causes & Fixes, E2E Testing Patterns, Financial / Critical Flow Testing, Flaky Test Patterns, Identify Flakiness, Page Object Model (POM) (+9 more)

### Community 99 - "AccountPage.vue"
Cohesion: 0.12
Nodes (10): updateLibrary, { account, session, updateLibrary, libraryRevision }, emit, refreshKey, resolvePlaylistMetadata(), snapshotError, snapshotStatus, { t } (+2 more)

### Community 100 - "tests/invites.rs"
Cohesion: 0.35
Nodes (11): a_registration_conflict_preserves_the_invite_and_creates_no_partial_account(), administrator_issues_an_invite_once_and_can_retry_with_the_same_key(), concurrent_registration_consumes_the_invite_once(), expired_and_revoked_invites_do_not_create_accounts(), invite_issuance_requires_an_active_administrator(), issue(), PASSWORD, password_login() (+3 more)

### Community 101 - "AudioService"
Cohesion: 0.18
Nodes (15): AudioService, Job, JobRequest, Audio, BeginPick, LoadedPath, open(), open_catalog_source() (+7 more)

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

### Community 106 - "ytdlp.rs"
Cohesion: 0.06
Nodes (34): DiscoveryService, ExternalTrack, MusicError, AuthRequired, DiscoveryBusy, InvalidQuery, ProviderFailed, ProviderTimeout (+26 more)

### Community 107 - "local_audio.rs"
Cohesion: 0.07
Nodes (26): allows_https_and_only_literal_loopback_for_http(), server_url(), valid_token(), LocalAudioProfile, expired_grant_does_not_end_local_session(), forged_signature_is_rejected(), offline_grant_checks_pin_subject_device_and_signature(), revocation_takes_the_grant_and_blocks_access() (+18 more)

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

### Community 112 - "auth/catalog/artwork.rs"
Cohesion: 0.13
Nodes (20): Cached, catalog_artwork(), clock(), data_url(), fetch(), get(), Kind, Recording (+12 more)

### Community 113 - "deserialize"
Cohesion: 0.24
Nodes (7): Entry, Evidence, protected(), protection(), ProtectionQuery, recording_ids(), rejects_duplicate_and_invalid_recordings()

### Community 114 - "conflicts/rename.rs"
Cohesion: 0.10
Nodes (15): playlist_removal_conflicts(), read_conflicts(), RemovalConflict, resolve(), resolve_playlist_removal(), availability_conflict_requeues_only_the_fresh_observation_after_restart(), batches_large_listening_payloads_within_the_request_limit(), invalid_receipt_rolls_back_the_batch() (+7 more)

### Community 115 - "duration"
Cohesion: 0.23
Nodes (5): Bucket, Limiter, Limiter<K>, LoginAttempts, MAX_BUCKETS

### Community 116 - "seeds.rs"
Cohesion: 0.23
Nodes (12): RADIO_SEEDS_PER_KIND, SEED_HALF_LIFE_DAYS, SEED_LONG_DAYS, SEED_RECENT_DAYS, rebuild_daily_carousels(), refresh_radio_seeds(), artist_score(), ArtistSignals (+4 more)

### Community 117 - "password_change.rs"
Cohesion: 0.16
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
Cohesion: 0.11
Nodes (16): SoundCloud, Windows, Внешний поиск: первый Windows-срез, Загрузки и офлайн, Клиент MeowWave, Подключение к серверу, Сохранение найденной записи, MeowWave Server (+8 more)

### Community 137 - "collections/handlers.rs"
Cohesion: 0.12
Nodes (12): CollectionRow, list_collection_items(), list_collections(), ensure_runs(), Recommendations, router(), CollectionKind, DailyMix (+4 more)

### Community 138 - "TESTS.md — Test Assets and Required Test Points"
Cohesion: 0.17
Nodes (11): 1. Test Entry Points, 2. Test Asset Map, 3. Cross-Boundary Contract Evidence, 4. Required Test Points, 5. Manual Verification Exits, 6. Current Gaps and Actions, 7. Maintenance Triggers, TEST-API-001 — Cross-Boundary Interface Contract (+3 more)

### Community 139 - "checks.yml"
Cohesion: 0.14
Nodes (13): concurrency, cancel-in-progress, group, env, RUST_VERSION, name, on, pull_request (+5 more)

### Community 141 - "compilerOptions"
Cohesion: 0.18
Nodes (10): compilerOptions, lib, module, moduleResolution, noEmit, skipLibCheck, strict, target (+2 more)

### Community 142 - "IntoResponse"
Cohesion: 0.24
Nodes (8): Candidate, ScoringSource, Embedding, Tags, batch_json(), item_json(), page(), response()

### Community 143 - "playlists/cache.rs"
Cohesion: 0.19
Nodes (14): decode(), items(), list(), load_items(), load_list(), LocalPage, OrderEdit, pending_items() (+6 more)

### Community 144 - "sources.rs"
Cohesion: 0.17
Nodes (8): list(), lookup(), LookupQuery, Matches, Page, Source, SourceInput, SourceMatch

### Community 145 - "ContextKind"
Cohesion: 0.20
Nodes (10): ContextKind, Album, Mix, Playlist, Queue, Radio, Thematic, Track (+2 more)

### Community 146 - "AudioError"
Cohesion: 0.11
Nodes (20): AudioError, AudioFormatUnsupported, AudioLinkStorageUnavailable, AudioPlaybackFailed, AudioProfileUnavailable, AudioUnavailable, DownloadBusy, DownloadCanceled (+12 more)

### Community 147 - "update_schedule"
Cohesion: 0.22
Nodes (7): get_schedule(), hhmm(), schedule_json(), timezone(), update_schedule(), ScheduleInput, ScheduleRow

### Community 148 - "sha256"
Cohesion: 0.20
Nodes (9): Pool, diversify(), seed_hash(), soft_candidates(), score_cmp(), empty_pool(), make_candidate(), score_changes_predictably_with_vector() (+1 more)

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

### Community 179 - "PRODUCT.md"
Cohesion: 0.33
Nodes (3): Каталог функций MeowWave, MeowWave, Требования MeowWave

### Community 180 - "interface"
Cohesion: 0.29
Nodes (6): interface, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 181 - "conflicts/rename.rs"
Cohesion: 0.29
Nodes (9): playlist_rename_conflicts(), read_rename_conflicts(), RenameConflict, RenameResolution, Discard, Retry, resolve_playlist_rename(), resolve_rename() (+1 more)

### Community 182 - "interface"
Cohesion: 0.29
Nodes (6): interface, default_prompt, display_name, short_description, policy, allow_implicit_invocation

### Community 183 - "auth_router"
Cohesion: 0.12
Nodes (9): event_pending(), playlist_page(), seed_event(), auth_router(), create_initial_admin(), main(), serve(), shutdown_signal() (+1 more)

### Community 184 - "CATALOG_STORAGE_PLAN.md"
Cohesion: 0.09
Nodes (20): Дополнительные задачи ADR-26…28, Общая definition of done, Открытые технические решения, Первый серверный срез в проверке, План реализации каталога, обложек и общего Storage, Повторная проверка первого блока, Последовательность, Статус META-00 (+12 more)

### Community 185 - "schema.d.ts"
Cohesion: 0.33
Nodes (5): components, $defs, operations, paths, webhooks

### Community 186 - "REGRESSION.md — Module Regression Ledger"
Cohesion: 0.40
Nodes (4): Module 01 — Data Ingestion, Module 02 — Cleaning, Module 04 — Temporary Utility, REGRESSION.md — Module Regression Ledger

### Community 187 - "Request"
Cohesion: 0.15
Nodes (13): Action, Pause, Play, Seek, Snapshot, Stop, Volume, Request (+5 more)

### Community 188 - "seal"
Cohesion: 0.15
Nodes (3): open(), seal(), list_radios()

### Community 189 - "REGRESSION.md — Module Regression Ledger"
Cohesion: 0.40
Nodes (4): Module 01 — Data Ingestion, Module 02 — Cleaning, Module 04 — Temporary Utility, REGRESSION.md — Module Regression Ledger

### Community 190 - "ServerConfig"
Cohesion: 0.32
Nodes (15): ServerConfig, claim(), EMBEDDING_JOB_KIND, enqueue(), process(), reconcile_cached(), slot(), cache_hit_avoids_audio_and_failure_does_not_publish() (+7 more)

### Community 198 - "slot_hour_ms"
Cohesion: 0.21
Nodes (16): SLOT_HOUR_MS, daily_slot(), slot_hour_ms(), clock(), poll(), exhausted_backup_attempts_close_job_and_row_together(), poll_creates_a_verified_backup_snapshot(), add_job() (+8 more)

### Community 199 - "ImportSource"
Cohesion: 0.15
Nodes (10): ImportSource, Csv, LocalFiles, M3u, M3u8, Manual, .NAMES, Spotify (+2 more)

### Community 200 - "ProviderPolicy"
Cohesion: 0.12
Nodes (14): Entry, LOCALE, now_ms(), read(), VERSION, write(), CachePolicy, Permanent (+6 more)

### Community 201 - "downloads.rs"
Cohesion: 0.40
Nodes (7): download_cancel(), download_list(), download_start(), download_status(), DownloadItem, DownloadService, DownloadStatus

### Community 202 - "Kind"
Cohesion: 0.20
Nodes (10): Kind, Checkpoint, Error, Finish, Interrupted, Pause, Resume, Seek (+2 more)

### Community 203 - "ConfigError"
Cohesion: 0.43
Nodes (4): ConfigError, Invalid, Missing, parse_env()

### Community 204 - "scheduler/mod.rs"
Cohesion: 0.29
Nodes (4): BACKUP_JOB_KIND, POLL, RESTORE_JOB_KIND, run_snapshot_jobs()

### Community 205 - "PlaylistCreationConflicts.vue"
Cohesion: 0.07
Nodes (33): conflicts, emit, failed, load(), props, resolve(), resolving, { t } (+25 more)

### Community 206 - "confirm"
Cohesion: 0.14
Nodes (8): confirm(), link(), publish(), applied_snapshot(), expire(), preview_row(), PreviewRow, PreviouslyApplied

### Community 207 - "useAccountSession.ts"
Cohesion: 0.13
Nodes (26): isQueueItem(), QueueItem, readQueue(), usePlaybackQueue(), add(), move(), remove(), save() (+18 more)

### Community 208 - "registration.rs"
Cohesion: 0.11
Nodes (16): bootstrap_admin(), BootstrapError, AlreadyInitialized, Clock, InvalidPassword, InvalidUsername, PasswordHash, Storage (+8 more)

### Community 209 - "service.rs"
Cohesion: 0.12
Nodes (15): lyrics_offline_cache(), lyrics_resolve(), NativeLyricsResponse, resolve(), LyricsError, LyricsCacheExpired, LyricsFormatUnsupported, LyricsLicenseDenied (+7 more)

### Community 210 - "vue"
Cohesion: 0.33
Nodes (13): android, enter(), mount, mountApp(), recording, signIn(), submit(), unmountApp() (+5 more)

### Community 211 - "SHARED_STORAGE.md"
Cohesion: 0.11
Nodes (15): Storage (ADR-24, план), Администрирование MeowWave, Аудиодвижок MeowWave, Общий Storage (план), Диск и восстановление (PROPOSED), Модель данных (PROPOSED), Общее хранилище MeowWave (ADR-23/24), Переносимость (ADR-26, приоритет над предыдущими примерами) (+7 more)

### Community 212 - "path"
Cohesion: 0.10
Nodes (10): account_device(), installation_id(), installation_survives_reopen_and_device_is_scoped_to_account_and_server(), read_id(), crypt(), FILE, INVALIDATED, LIMIT (+2 more)

### Community 213 - "useLibrarySync"
Cohesion: 0.36
Nodes (9): failure(), retryable, useLibrarySync(), cancelTimer(), onVisibilityChange(), schedule(), update(), wake() (+1 more)

### Community 214 - "lrclib.rs"
Cohesion: 0.35
Nodes (6): LrclibAdapter, match_distance(), normalized(), Track, track_text(), validate_query()

### Community 215 - "create_preview"
Cohesion: 0.16
Nodes (8): hex_digest(), create_preview(), read_preview(), render_preview(), StoredSnapshot, PreviewInput, response(), Preview

### Community 216 - "recommendations/models.rs"
Cohesion: 0.17
Nodes (9): PageQuery, SeedKind, Artist, Recording, StreamCreate, StreamKind, Radio, Wave (+1 more)

### Community 217 - "auth/likes.rs"
Cohesion: 0.32
Nodes (13): base_version(), conflict_review_preserves_intent_and_retries_with_a_new_key(), DesiredLike, enqueue(), insert(), like_conflicts(), LikeConflict, read_conflicts() (+5 more)

### Community 218 - "insert_run"
Cohesion: 0.31
Nodes (4): has_run(), insert_run(), ISSUANCE_RETENTION_DAYS, record_issuances()

### Community 219 - "provider/tests.rs"
Cohesion: 0.36
Nodes (8): disabled_provider_never_fetches(), external_id_search_takes_precedence(), license_denied_blocks_display(), lrc_preferred_over_plain(), offline_read_requires_license_cache_and_offline(), permanent_cache_never_expires(), provider(), ttl_cache_expires_at_threshold()

### Community 220 - "DownloadsPanel.vue"
Cohesion: 0.17
Nodes (11): cancel(), emit, error, items, refresh(), status, { t }, cancelDownload() (+3 more)

### Community 221 - "uses"
Cohesion: 0.24
Nodes (10): steps, runs-on, steps, timeout-minutes, steps, RUSTUP_TOOLCHAIN, client-lint, env (+2 more)

### Community 222 - "lyrics_profile.rs"
Cohesion: 0.36
Nodes (3): LyricsProfile, LyricsProfile<'a>, LyricsScope

### Community 223 - "lrclib/tests.rs"
Cohesion: 0.39
Nodes (6): ambiguous_tracks_and_invalid_requests_are_not_accepted(), disabled_gate_precedes_request_construction(), external_id_requires_same_id_and_metadata_and_falls_back_to_plain(), fixture(), query(), search_decodes_array_and_rejects_wrong_metadata()

### Community 227 - "audio.rs"
Cohesion: 0.19
Nodes (13): audio_control(), audio_open(), audio_open_catalog_source(), audio_open_external(), audio_open_managed(), AudioSnapshot, PlaybackState, Ended (+5 more)

### Community 228 - "Current"
Cohesion: 0.29
Nodes (6): Current, Availability, Like, Playlist, Preferences, Saved

### Community 229 - "metadata_api.rs"
Cohesion: 0.31
Nodes (5): authorize(), failure(), import_release(), search(), SearchQuery

### Community 230 - "jobs"
Cohesion: 0.29
Nodes (7): runs-on, timeout-minutes, runs-on, timeout-minutes, jobs, api-contract, client-tauri-build

### Community 231 - "DOWNLOADS.md"
Cohesion: 0.15
Nodes (10): Загрузки MeowWave, Новый путь получения (план, ADR-23/24), Реализованный Windows-срез AUDIO-02, Синхронизация загрузок по лайкам, Аудиоэмбеддинги MeowWave, Протокол (PROPOSED), Формат и доверие, Локальное хранение и очистка MeowWave (+2 more)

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

### Community 241 - "resolve_track"
Cohesion: 0.29
Nodes (10): resolve_track(), ImportItem, CANDIDATE_LIMIT, fingerprint(), match_item(), MatchOutcome, REPORTED_CANDIDATES, analyze() (+2 more)

### Community 242 - "DEPLOYMENT.md"
Cohesion: 0.18
Nodes (7): Развёртывание MeowWave, Целевое размещение владельца (ADR-23/24), Планировщик MeowWave, Безопасность MeowWave, Граница доверия Storage (план), MeowWave Server, Координация Storage (план, ADR-23/24)

### Community 243 - "ItemState"
Cohesion: 0.20
Nodes (7): ItemState, Duplicate, Exact, Probable, Unavailable, Unmatched, PreviewItem

### Community 244 - "tests/fixtures.rs"
Cohesion: 0.44
Nodes (7): aggregate_queue_follows_the_dirty_day_marks(), poll_recomputes_dirty_days_from_the_source_events(), add_listening_fixture(), DAY_START, dirty_days(), mark_day_dirty(), NEXT_DAY_START

### Community 245 - "release_sync.rs"
Cohesion: 0.36
Nodes (5): payload(), Placement, Projection, publish(), SELECT_RELEASE

### Community 246 - "Status"
Cohesion: 0.33
Nodes (6): Status, Applied, Blocked, Conflict, Duplicate, Rejected

### Community 247 - "ARCHITECTURE.md"
Cohesion: 0.33
Nodes (3): Архитектура MeowWave, Общий клиент MeowWave, Технологический стек MeowWave

### Community 248 - "Служебный отчёт исследования MeowWave"
Cohesion: 0.40
Nodes (5): Карта интерфейсов, Метод и границы, Механизмы и доказательства, Противоречия и решения, Служебный отчёт исследования MeowWave

### Community 249 - "Архитектурные решения MeowWave"
Cohesion: 0.67
Nodes (3): Архитектурные решения MeowWave, Решения владельца от 9 декабря 2026 года, Уточнения владельца 2026-12-09

### Community 250 - "Музыкальные метаданные MeowWave"
Cohesion: 0.67
Nodes (3): Автоматическое обогащение каталога (ADR-25), Музыкальные метаданные MeowWave, Первый серверный срез (проверяется)

## Knowledge Gaps
- **302 isolated node(s):** `Open`, `OpenExternal`, `OpenManaged`, `Checkpoint`, `Snapshot` (+297 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 2054 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **17 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `vue` connect `vue` to `client/package.json`, `AccountDevices.vue`, `platform/index.ts`, `AccountPage.vue`, `LocalPlayer.vue`, `App.vue`, `CatalogResults.vue`, `PlaylistCreationConflicts.vue`, `parsers.ts`, `useAccountSession.ts`, `LikeConflicts.vue`, `WorkspacePage.vue`, `ExternalSearchPanel.vue`, `useLibrarySync`, `DownloadsPanel.vue`, `LyricsPanel.vue`, `PlaylistTracks.vue`?**
  _High betweenness centrality (0.110) - this node is a cross-community bridge._
- **Are the 44 inferred relationships involving `AuthFailure` (e.g. with `create_user()` and `reset_password()`) actually correct?**
  _`AuthFailure` has 44 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Open`, `OpenExternal`, `OpenManaged` to the rest of the system?**
  _302 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `user_id` be split into smaller, more focused modules?**
  _Cohesion score 0.10007610350076103 - nodes in this community are weakly interconnected._
- **Why does `AuthFailure` connect `AuthFailure` to `collections/handlers.rs`, `admin.rs`, `sources.rs`, `auth/login.rs`, `update_schedule`, `src/imports.rs`, `local_peer`, `push.rs`, `config.rs`, `src/catalog.rs`, `src/playlists.rs`, `json`, `metadata.rs`, `sync/snapshots.rs`, `pipeline.rs`, `sync.rs`, `auth/admin_backups.rs`, `list`, `local_peer`, `auth/preferences.rs`, `embeddings.rs`, `search.rs`, `require_active`, `idempotency_key`, `seal`, `collection.rs`, `proposals.rs`, `stats.rs`, `src/catalog/artwork.rs`, `confirm`, `registration.rs`, `auth/refresh.rs`, `create_preview`, `now_ms`, `apply`, `next.rs`, `metadata_api.rs`, `resolve_track`, `deserialize`, `release_sync.rs`?**
  _High betweenness centrality (0.050) - this node is a cross-community bridge._
- **Are the 5 inferred relationships involving `AuthError` (e.g. with `apply()` and `storage_error()`) actually correct?**
  _`AuthError` has 5 INFERRED edges - model-reasoned connections that need verification._
- **Should `scheduler/queue.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.10256410256410256 - nodes in this community are weakly interconnected._