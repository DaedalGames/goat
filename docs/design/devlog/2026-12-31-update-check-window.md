# Desktop update check window

## Scope

F includes `goat2_update-notices` at `80dada8e6cbc3498f99136f992b816054a217bc5` through a local merge. The requested starting base was `fdf5020d277546f37dc11bd88f3a2c9fbf56e843`, and F preserves its own implementation commit. The parent branch remains unchanged.

`apps/desktop/src/updates/menuUpdateCheck.ts` keeps its ten native dialog branches as the fail-safe. After a successful update check it can hand the state to the renderer-owned update surface. The handoff returns to the native dialog when the target window is absent, destroyed, crashed, failed to load, or does not expose a ready renderer.

`apps/desktop/src/main.ts` now returns the window activated by `activateTrayWindow`, including a newly created window. `apps/desktop/src/mainReady.ts` waits for the main renderer and the sidebar update trigger readiness marker before sending one `open-update-check` action.

`apps/web/src/updates/ProviderUpdatesTrigger.tsx` forwards that explicit menu action to E's shared `UpdateButton` popover without calling `checkForUpdate` a second time. Normal user interaction can still open the existing fleet surface. `DesktopAppRow` and `HostCoreNotice` remain the owners of app-update and hostCore state. `apps/web/src/desktop/OlderHostBanner.tsx` remains visible because its service-version comparison is separate from `hostCore`.

## Verification

- `NOT RUN: all prior F checks on c447c12a521746e27da11070c068a1d57fa854a5 are stale after parent 80dada8e6cbc3498f99136f992b816054a217bc5 and are not evidence for this head.`
- `git diff --check` was run after the parent merge and source adjustment.
- New focused coverage still needs a fresh run on the merged head for the shared popover menu handoff and native fallback.

## NOT RUN

- `NOT RUN: packaged app install or relaunch`, because the task forbids touching the running app.
- `NOT RUN: goat_screen_run Light/Dark capture`, pending the coordinator turn for web verification.
- `NOT RUN: independent read-only review`, pending the pre-PR review step.
- `NOT RUN: PR Fast Gate`, `Repo Ratchets & Bloat Gate`, and UI screenshot evidence, pending exact-head publication.

## Risks

The existing cxc lint command reports pre-existing file-size, branch-count, and fixed-sleep findings in the touched modules. Exact-head ratchet results remain to be collected after the parent merge.
