---
name: meowwave-boundaries
description: Use for auth, API/IPC changes, migrations, data ownership, file publication, cross-module or cross-service behavior.
---

# Контракты и границы

Read only the affected section of [architecture](../../../docs/ARCHITECTURE.md), [security](../../../docs/SECURITY.md), and the corresponding contract/code. Determine owner, entry point, downstream consumers, persistence and failure modes.

- REST: OpenAPI, generated types, router access, stable errors, bounds, cursor/scope, auth/role tests. Native IPC: typed handler, manifest, ACL and generated TS.
- State: explicit owner/device/profile, transaction and idempotency, duplicate/stale response and cancel/fence; preserve offline, old files, migrations and rollback. Never change applied migrations.
- Untrusted file/URL: do not expand trust to signed locations/redirects or arbitrary paths; size and measured identity, hash/atomic publication, minimal privilege and no secrets in logs. Do not fetch protected media for tests.
- Cross-service: verify actual payload/schema/fingerprint and both caller/provider behavior; retain compatibility or deploy matching components. No new subsystem for a localized fix.
- Regression for failure plus positive case; inspect diff for unrelated changes. Update a doc only if the actual contract, invariant or operation changes. No requirement ledger or mandatory full architecture audit.
