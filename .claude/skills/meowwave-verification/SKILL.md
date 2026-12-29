---
name: meowwave-verification
description: Use for CI failures, native/platform integration, multi-layer regressions, or E2E verification; not for simple text edits.
---

# Проверки

Use [TESTING.md](../../../docs/TESTING.md), actual tests, package scripts and CI. Start with the failed step/stack trace, confirm the expected behavior and current head, reproduce as tightly as practical. For code, add a focused regression; for CI, keep all meaningful assertions and do not skip checks.

- Targeted unit/integration first. Contract and downstream tests for changed interfaces; UI behavior with native/Chromium distinction.
- Files: interrupted transfer, restart, retry, wrong hash/version, old asset preserved, identity/scope. Network failure and absent result are distinct.
- CI: read exact failing job, retry only demonstrably transient infrastructure failures. If a new test is expected, keep strict test counts in smoke in sync; never mask failing tests.
- Use synthetic fixtures; avoid large logs and external protected files. Preserve production configurations.
- Report actual executed commands/results and unverified device cases; green CI does not prove a physical device. No blanket test inventory or duplicated report.
