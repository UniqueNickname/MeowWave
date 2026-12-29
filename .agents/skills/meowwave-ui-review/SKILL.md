---
name: meowwave-ui-review
description: Use only for visible UI/UX work in MeowWave: design, interaction, accessibility, responsive layouts, visual audit, and motion.
---

# MeowWave UI

Read [Ambient Glass](../../../docs/UI_GUIDELINES.md) and the target component, nearby shared components/tokens and supplied Penpot reference. Preserve behavior/platform and visual language. Fix the requested surface; do not redesign unrelated screens.

1. Audit the actual screen: information hierarchy, spacing, contrast, truncation, duplicate boxes/controls, meaningful content vs decoration. Identify the concrete usability problem before editing. For major redesign, propose a bounded direction first; for small fixes proceed.
2. Use existing semantic palette, typography mixins, Lucide, controls and responsive layout. Match product context rather than inventing generic template cards, arbitrary gradients, pills or excessive borders. Prioritize album artwork and real music states.
3. Make UI states honest and legible: actual loading/empty/error/progress, feedback, retry, keyboard/touch, accessible name/focus/contrast. Long artist/album titles and localizations must not clip required information. Test non-happy paths, dense lists, no-data.
4. Motion only where it explains continuity or acknowledges action. Fast reversible transitions, ease-out on enter, immediate repeated clicks; prefer opacity/transform, no layout thrashing, honor reduced motion. No long animation on routine navigation. Respect native Android controls, safe areas, Back and WebView limits.
5. Compare screenshots at relevant desktop/mobile sizes (RU/EN); test actual behavior using Playwright/native when feasible. Separate actual failures from visual polish; prioritize broken workflows/accessibility before aesthetics. Reuse existing library; no dependency, new palette or large global redesign for a tiny change.

## Optional references (do not load unless specific need)
- [Unslop — Damir Sokolovsky](https://github.com/heydamir/unslop), CC BY 4.0: targeted visual audit, remove generic design without changing product character.
- [Emil Kowalski's skills](https://github.com/emilkowalski/skills), MIT: interaction timing, interruptibility, native-feeling gestures, layout shift, motion review.
- [Impeccable — Paul Bakaus](https://github.com/pbakaus/impeccable), Apache-2.0: critique, harden, adapt and polish a scoped UI against the established system.
- [UI/UX Pro Max](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill): responsive accessibility, resilient text, appropriate industry patterns. MeowWave tokens and Penpot override generic style suggestions.

These are references, not installed executable dependencies or mandatory context. Prefer the compact guidance here; investigate upstream only when relevant.
