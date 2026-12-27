# Adding an account without a name, and names that fill themselves in

## Goal
A person adds a second account of a provider by pressing one button. No name is asked for. Once the account is signed in, every
screen shows the account it really is. A name the person typed always wins, and typing one stays optional.

## Baseline & Audit Evidence
Baseline `07156248130` (`goat2`), read 2026-12-27.

- Observed: `apps/web/src/providers/AddAccountModal.tsx` keeps Continue disabled until a name is typed. Ids are already `codex-2`, `codex-3`.
- Observed: iOS `SettingsAddProviderAccountModel.save` stops with "Enter a name for this account." and makes ids from the name (`codex_work`).
- Observed: Android `ProviderAccountsController.save` returns when the name is empty, and the dialog disables its button.
- Observed: `goat2 provider add` needs `--alias`. `provider.add` (MCP) needs `instanceId`, its `displayName` is already optional.
- Observed: the host stores and sends one `displayName`, and accepts an instance without one.
- Observed: `isAdded` (`apps/web/src/providers/view.ts`) lists a switched-off account only when it has a name, so an unnamed one would vanish.
- Observed: account labels on the wire are masked addresses by contract (`ProviderWireUsage.accountLabel`).

## Decisions
1. **The automatic name is its own field.** `ServerProviderEntry.accountName` is computed by the machine that owns the account and never stored.
   `displayName` stays the person's own name. Clients send `displayName` back when they switch an account on or off, so an automatic name put
   there would turn into a typed one and go stale after the next sign-in.
2. **One order everywhere:** `displayName`, then `accountName`, then the slot ("Account 2", "Codex 2").
3. **What the name is.** The signed-in address, masked as everywhere else (`j•••@example.com`), else the organization or plan label, else the plan.
   Never a token, a key, an endpoint or an account id. Two accounts of a provider that would read the same get their id added.
4. **When it is there.** Only while the account is signed in and the provider has more than one account. A provider with one account keeps
   reading "Codex" (PHIL-02, default is silent). Registry agents are separate programs and never get one.
5. **Ids** are the next free `<driver>-<n>`, from 2, compared without letter case, whether or not a name was typed. This replaces the ids iOS made from names.
6. **An empty name is sent as no `displayName` at all**, never as an empty string or a made-up one.
7. **Clearing a name** in an edit form brings the automatic one back.

## Slices
| Slice | Files |
|---|---|
| Host, CLI, MCP | `goat2-contracts`, `goat2-host-engines`, `goat2-host-ws`, `goat2-host-cli`, `goat2-host-mcp-dispatch`, catalog |
| Web, desktop | `apps/web/src/providers`, `packages/goat2-client`, `packages/shared`, `packages/contracts`, nine languages |
| iOS | `apps/mobile-ios` |
| Android | `apps/mobile-android` |

## Verification Proofs
To be filled in.

## Open Gaps
To be filled in.
