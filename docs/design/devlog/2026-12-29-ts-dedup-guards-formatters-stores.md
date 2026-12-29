# TS Deduplication: Record Guards, Luminance/UTF-8/Byte Formatters & Scoped Stores

## Goal
Deduplicate pure TypeScript guards, math/string/byte formatters, and `useSyncExternalStore` scope boilerplate across `@goat2/client` and `apps/web` with zero visual UI changes, zero wire/contract changes, and zero Rust/Cargo builds.

## Baseline & Audit Evidence
- Baseline commit: `fe74019ce3b39a95588a15278011a2475d2458b3` (`origin/goat2`, 2026-12-29).
- Work class: **C3** (shared TypeScript helpers across `@goat2/client` and `apps/web`).
- `RESEARCH-GATE-01`: Skipped as a revertible internal TypeScript deduplication with no outside facts and a known target pattern specified in the lane brief; all 26 target files and repo layer/ratchet/i18n/test constraints were audited directly prior to editing.
- Pre-build A-Gate audit findings (inferred/observed from reading code):
  1. `scripts/frontend-layers.json` classifies `apps/web/src/lib/` as `L2-kit` (`may_import`: `L0`, `L1`, `L1-lifted`, `L2-leaf`). Thus `apps/web/src/lib/records.ts` can import `isRecord` from `@goat2/client` (`L1`), while `apps/web/src/lib/scopedStore.ts` must not import `L4` modules (such as `../host/desktopHostEndpoint.ts`) and instead accepts an `onSubscribe` lifecycle hook.
  2. `apps/web/src/fleet/fleetDecommissionClient.ts:61` named its domain validator `isRecord(value): value is MachineDecommissionRecord`; renamed to `isDecommissionRecord` backed by canonical `isRecord`, and simplified `errorOf` via `asRecord`/`asNonEmptyString`.
  3. `packages/goat2-client/src/muxLayoutCodec.ts:58` uses an untrimmed type-predicate `nonEmptyString(value): value is string` with `.filter(...)`; renamed to `isNonEmptyString` to preserve exact predicate semantics while deduplicating `isRecord`.
  4. `apps/web/src/appearanceThemeImport.ts` operates on `0..1` sRGB tuples (`RgbTuple`), while `terminalColorBlend.ts`, `vscodeThemeImport.ts`, and `themePalette.ts` operate on `0..255` sRGB channels. Exporting `relativeLuminanceUnit` (0..1) and `relativeLuminance` (0..255) from zero-runtime-import `apps/web/src/terminal/ghostty/terminalColorBlend.ts` covers all four modules without dragging `culori` (`themePalette.ts`) into boot/terminal chunks.
  5. `apps/web/src/slot-features/bot-inspector/libraryItems.ts` (`BotLibrary.test.tsx`, `botHomeRules.test.ts`) expects compact 1-decimal scaling (`"2.0 KB"`, `"50 KB"`, `"3.0 MB"`) and empty string for negative/NaN inputs. Parameterizing `apps/web/src/lib/formatBytes.ts` with `options?: { maxDecimals?: 1 | 2 }` and a finite non-negative guard shares the single scaling/locale loop while keeping zero UI string regressions.

## Decisions
1. **Canonical record guards**: Added `packages/goat2-client/src/shared/records.ts` (`isRecord`, `asRecord`, `nonEmptyString`), re-exported `isRecord` through `packages/goat2-client/src/memoryParsers.ts` (preserving the existing `@goat2/client` barrel export without touching out-of-scope package/index barrels), wired `asRecord` into `memoryParsers.ts`, `fleetUpdateRpc.ts`, `openCodexSyncRpc.ts`, and `secretRequestExtras.ts`, and backed `apps/web/src/lib/records.ts` on `@goat2/client`'s `isRecord`.
2. **Luminance / UTF-8 / Byte formatters**:
   - Deduplicated `relativeLuminance` and `contrastRatio` across `appearanceThemeImport.ts`, `vscodeThemeImport.ts`, `themePalette.ts`, and `terminalColorBlend.ts` (plus reusing `contrastRatio` from `lib/cssColorParse.ts` in `appearanceThemeImport.ts`).
   - Replaced duplicate `utf8ByteLength` implementations in `packages/goat2-client/src/snapshotCache.ts` and `packages/goat2-client/src/shared/htmlRenderLinkGuard.ts` with `packages/goat2-client/src/utf8.ts` (with `stopAbove` early-exit in `htmlRenderLinkGuard.ts`).
   - Consolidated byte formatters in `apps/web/src/slot-features/bot-inspector/libraryItems.ts`, `apps/web/src/desktop/snapShot.ts`, and `apps/web/src/lib/attachmentUpload.ts` onto `apps/web/src/lib/formatBytes.ts`.
3. **Shared scoped store**: Extracted `apps/web/src/lib/scopedStore.ts` (`createScopedStore`: `entries`, `getOrCreateEntry`, `emit`, `getStableSubscribe`, `getStableSnapshot`, `noopSubscribe`, `noopSnapshot`) with React `<StrictMode>` subscribe-ref re-pinning and 64-key inactive cache pruning, collapsing the 3 verbatim copies in `asideDiagnosticsStore.ts`, `chromeBridgeStore.ts`, and `connectorsStore.ts`.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/ts-dedup-guards-formatters-stores` | TS dedup lane | `@goat2/client` + `apps/web` non-visual TS dedup | pending commit (2026-12-29) |

## Verification Proofs
- `pnpm --filter @goat2/client typecheck` -> PASS (0 errors)
- `pnpm --filter @goat2/client test` -> PASS (372 test files, incl. new `src/shared/records.test.ts`)
- Targeted `@goat2/web` Vitest suites (28 test files covering every touched module, incl. `lib/scopedStore.test.ts`, `lib/formatBytes.test.ts`, `bot-home/botHomeRules.test.ts`, `slot-features/bot-inspector/BotLibrary.test.tsx`, `desktop/snapShot.test.ts`, `openVsxThemes*.test.*`, `appearanceSettings.test.tsx`, `vscodeThemeImport*.test.*`, `lib/themePalettes.test.ts`, `terminal/ghostty/terminalColorBlend.test.ts`, `state/pullRequests.test.tsx`, `fleet/fleetDecommissionClient.test.ts`, `components/chat/SecretRequestCard.behavior.test.tsx`, `settings/ChromeExtensionBridgeCard.test.tsx`, `settings/connectors/connectorsStore.test.ts`, `providers/AsideDetailsFields.test.tsx`, `slot-features/mcp-app/McpAppFrame*.test.tsx`, `components/chat/MessageFileCard.test.tsx`, `components/files/AttachmentFilePreview.i18n.test.tsx`, `composer/{audio,video}Attachment.test.tsx`) -> PASS
- `pnpm check:i18n` -> PASS (9 languages, 17111 keys, 0 problems)
- `pnpm check:frontend` -> PASS (4783 files, 0 layer violations)
- `pnpm check:ratchets` -> PASS (0 failures; 0 unwired seams; 5 ratchets improved below ceiling)
- `python3 scripts/check-layers.py --manifests` -> PASS (80 crates, 0 violations)
- `node apps/web/scripts/check-web-flat.mjs` -> PASS
- Replacement check (`git grep` for deleted local `isRecord` / `relativeLuminance` / `themeRelativeLuminance` / `utf8ByteLength` / `formatByteSize` across all touched modules) -> 0 remaining duplicates.
- NOT RUN: Cargo/Rust checks (prohibited on this lane host; zero `.rs` files changed); full `apps/web` `tsc` (7 GB heap exceeds host RAM; covered by Stage 1 Fast CI); Playwright UI screenshots (zero visual UI changes).

## Open Gaps
- Pending: commit, `node scripts/check-discipline.ts origin/goat2 HEAD`, Opus 5.6 cross-model review via `task.create`, push branch, and open PR against `goat2` (Stage 1 wait; no merge).
