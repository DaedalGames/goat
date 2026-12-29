# Images from another thread show in chat

## Goal
An assistant reply can embed an image that another thread of the same host keeps, and it shows on the desktop and web
app, on paired phones and through paired machines. Everything else in GOAT's data folder stays refused.

## Baseline & Audit Evidence
Baseline 2027172f14, 2026-12-29.

- Reported (JUN, 2026-12-29): five PNGs from another thread's `blobs/`, embedded by absolute path in a bot's reply, showed
  "Image unavailable (Access to this path is restricted.)" on PC and phone.
- Observed: new tests asking for another live thread's image failed on the baseline with `WorkspacePathOutsideRoot`. The
  reported thread itself was not read.
- Read in code: `mint_workspace_asset` (`crates/goat2-host-assets/src/assets/host_media.rs`) looked in the asking thread's own
  `blobs/` only, then the data folder guard (`files/policy.rs`, `classify_internal_subpath`) refused the path. The text comes
  from `packages/goat2-client/src/shared/workspaceFileRead.ts`. A path that a client shortened below the working folder,
  and the paired-machine route for bots without a workspace, refused it as well.
- Read in code: ordinary images outside the data folder already showed (caches, temporary folders, other projects).

## Decisions
- Agent: another thread's image shows when it lies directly in `threads/<id>/blobs/` or anywhere in
  `threads/<id>/artifacts/`, and both threads have a live card. Images only. The owner's app could already fetch any
  thread's blob by sending that thread's id, so this gives it no new reach.
- Audit (Claude Opus 5.6, high): a paired machine gets such an image only when the asking thread's own assistant or tool
  output names that exact file, whichever thread it asks through. Older routes with the same permission stay as they were:
  a machine can ask as the owning thread, or use `create_asset_url` with an attachment id.
- Agent: images of bots and threads that are kept out of shared memory show too. That setting limits what agents read. The
  image goes to the owner's screen, and no agent, chat channel or outside party receives bytes or a URL.
- Agent: `agent-downloads/`, the old `<data>/scratch/`, `media-gen/`, `tool-output/` and `uploads/` stay refused. Their folders do
  not name a live thread, so the same check is not possible.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `fix/local-image-path-access-policy` | host assets | policy, tests | delivered as a git bundle (2026-12-29) |

## Verification Proofs
Linux, Rust 1.95, on the working tree that became the delivered commit.

- New tests on the baseline code: refused with `workspace_path_outside_root` in the unit tests, `workspace_files`, `phone_ws` and
  `remote_panels`.
- `cargo test -p goat2-host-assets` -> 446 passed.
- `cargo test -p goat2-host --test workspace_files --test remote_panels --test phone_ws --test remote_thread_view` -> 173
  passed.
- `cargo test -p goat2-host-ws` -> 858 passed, 1 ignored.
- `cargo clippy -p goat2-host-assets -p goat2-host-ws -p goat2-host --all-targets -- -D warnings` -> clean.
- `cargo fmt --all --check`, `pnpm check:ratchets`, `node scripts/check-discipline.ts`, `pnpm check:parity` -> clean.
- Review by Claude Opus 5.6 (high): plan audit, then two rounds on the code. Last verdict PASS, no open P0, P1 or P2.

NOT RUN: the desktop, iOS and Android apps themselves, macOS and Windows builds and tests, the web, iOS and Android suites, the
full Rust workspace suite.

## Open Gaps
- Windows: a blob's hard-link count and file identity are not checked when it is served, and a link to another media file in
  the same blobs folder is followed. This is already so for a thread's own blobs. Next step: check the resolved name, link
  count and identity on the opened handle, for every thread.
- A paired machine reads completed messages only, so an image in a reply that is still streaming can be refused until the
  message completes.
- The naming check skips the person's messages but reads handoff summaries, which can repeat a path the person typed
  (read in code by the reviewer, not reproduced). This is older than this change. Next step: read assistant and tool items
  only.
- Browser downloads in `agent-downloads/` do not show when a reply embeds them. Next step: decide whether they should.
