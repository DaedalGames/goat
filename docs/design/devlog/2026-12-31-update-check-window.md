# Desktop update check window

## Scope

F is based on `goat2_update-notices` at `3d4b7a3407251253ae58d8267b85ad5c4c2f8ea1`. The requested starting base was `fdf5020d277546f37dc11bd88f3a2c9fbf56e843`, which is an ancestor of the parent. The parent branch remains unchanged.

`apps/desktop/src/updates/menuUpdateCheck.ts` keeps its ten native dialog branches as the fail-safe. After a successful update check it can hand the state to the renderer-owned update surface. The handoff returns to the native dialog when the target window is absent, destroyed, crashed, failed to load, or does not expose a ready renderer.

`apps/desktop/src/main.ts` now returns the window activated by `activateTrayWindow`, including a newly created window. `apps/desktop/src/mainReady.ts` waits for the main renderer and the sidebar update trigger readiness marker before sending one `open-update-check` action.

`apps/web/src/updates/ProviderUpdatesTrigger.tsx` opens the existing `UpdateEverythingDialog` from that action without calling `checkForUpdate` a second time. `DesktopAppRow` and `HostCoreNotice` remain the owners of app-update and hostCore state. `apps/web/src/desktop/OlderHostBanner.tsx` remains visible because its service-version comparison is separate from `hostCore`.

## Verification

- `scripts/disk-preflight.sh` passed before each heavy command. Free space stayed above 120GB and observed load stayed below one per core.
- `pnpm --filter @goat2/desktop exec node --test src/updates/DesktopUpdates.test.ts` passed 39 tests.
- `pnpm --filter @goat2/desktop typecheck` passed.
- `pnpm --filter @goat2/web exec vitest run src/updates/ProviderUpdatesAction.desktop.test.tsx --reporter=dot` passed 18 tests in 2 files.
- `pnpm --filter @goat2/web typecheck` passed.
- `git diff --check` passed.
- New focused coverage proves a healthy renderer owns the result without a second check and that a failed handoff keeps the native fallback.

## NOT RUN

- `NOT RUN: packaged app install or relaunch`, because the task forbids touching the running app.
- `NOT RUN: goat_screen_run Light/Dark capture`, pending the coordinator turn for web verification.
- `NOT RUN: independent read-only review`, pending the pre-PR review step.
- `NOT RUN: PR Fast Gate`, `Repo Ratchets & Bloat Gate`, and UI screenshot evidence, pending exact-head publication.

## Risks

The existing cxc lint command reports pre-existing file-size, branch-count, and fixed-sleep findings in the touched modules. The F production delta is 90 lines, below the 500-line limit. Exact-head ratchet results remain to be collected.
