---
name: graphify
description: Optional focused navigation of existing project graph for unknown cross-module relationships, architecture audits or explicit graph refresh. Not needed for known files or simple changes.
---

# Graphify

If a relationship is unknown, prefer a bounded query against graphify-out/graph.json: graphify def NAME; callers/callees NAME; chain FROM TO; importers FILE; tests NAME; outline FILE. For a broad relationship use graphify query, path or explain. Verify actionable results in current source; graph can be stale. Use direct file reads and rg when simpler. Do not load graph.json or GRAPH_REPORT.md into context wholesale.

The generated artifacts are not normative. Normal PRs do not regenerate or commit them. For explicit refresh, use the existing Refresh Graphify on main workflow (pinned graphifyy[sql]==0.9.128) and its safeguards; local graphify update . for an intentional graph task only. Do not hand-edit graph artifacts or disable the shrink/race guard. Use native source when graph unavailable; no need to install it for a trivial fix.
