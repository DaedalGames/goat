# Desktop update and startup notices

## 2026-12-31 · Roadmap

Base `fdf5020d277546f37dc11bd88f3a2c9fbf56e843` on `goat2_update-notices`.
The demo workspace showed both a ready row and rail count, then a separate completion toast.
At GOAT 1 `916b5ccc1b2`, `apps/web/src/components/sidebar/SidebarUpdatePill.tsx:390-412,504`
kept local restart and fleet updates accessible.

1. Move readiness and completion to the update control. Preserve installation confirmation inside the working screen boundary.
   Plan review found that `apps/desktop/src/main.ts:221-222` separates popouts from main windows.
   Include popouts only in updater broadcasts and verify the independent offline entry before removing the rows.
2. Move the cleanup preview to Inbox. Require an explicit review before marking the matching preview seen.
3. Include remote critical disk readings in the status banner before removing foreground toasts. Preserve system preferences and scoped storage settings.

NOT RUN: product checks at roadmap stage. Each implementation records its own results.
