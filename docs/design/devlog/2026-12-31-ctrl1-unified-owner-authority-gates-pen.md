# CTRL-1: one owner authority, direct gates in full access, pen.* by default

## Goal

A top-level conversation of the owner and a top-level conversation of an active bot of the owner can do the same
things. In `full-access` they control GOAT directly. Elsewhere one card in the chat asks. Three actions ask in every
mode: `vaultFenceEnabled`, `machine.decommission` and `identity_set`.

## Baseline & Audit Evidence

Baseline `c848569e7cc` (origin/goat2, 2026-12-31). Read from code at that commit:

- Four sites decided by the kind of thread, two of them in opposite directions. `extra_dispatch/ssh.rs` and
  `control/repl.rs` took User threads only. `mcp_ops/guards.rs` and `part5_ops.rs` (`project.create`,
  `project.update`, `project.clone`, `project.delete`, `thread.delete`) took Bot threads only.
- Six gates asked in full access: `secret.fetch`, `machine.trust`, `machine.forget`, `storage.clean`, turning on
  `shareActiveThreadMcp`, and `workflow.run` with paths outside its workspace.
- The five `pen.*` write tools were off by default. Turning them on would not have helped: the function that enrolls an
  approver key had no production caller, so no signed offer could be approved, and the channel that carried the invite
  had no production subscriber.

## Decisions

- **Owner (2026-12-31):** the policy above. It replaces the 2026-12-29 decision on `machine.trust`, `machine.forget` and
  R4 pairing in [DECISIONS.md](../../DECISIONS.md).
- **One check.** `bot::capabilities::is_local_owner_conversation` and, for MCP callers, `authorize_local_owner`. The
  lineage part moved there from `chrome_authorizer.rs`, which now uses it too. A User thread launched from another machine
  keeps its authority only while that machine is trusted and recorded as a personal origin. Before, any User thread passed.
  A side chat, fork or launch keeps the authority of what it was made from, so one made from a child or worker has none.
- **Checks on the kind of thread that stay.** Workspace, repo map, upload and forge folder checks ask whether a thread has
  a folder. `requires_remote_session_capabilities` decides whether this machine vouches to another one that a person's own
  thread started a launch. Neither decides what the owner may do here.
- **Lifted gates need a person behind the run.** Scheduled, unattended and unverified runs still get a card in
  `full-access`, as for the gates lifted on 2026-12-18.
- **Deletions too (owner, 2026-12-31, asked during this work).** `project.delete`, `thread.delete` and
  `thread.delete_finished` have their own approval code and asked in every mode. They now run directly in a person's
  full-access run. `project.delete` was refused outside full access and now opens a card there. A Decline earlier in the
  run still stands after the thread is raised to full access.
- **`secret.fetch` no longer needs the Vault fence** to run without a card in a person's full-access run.
- **`pen.*` uses the ordinary write gate.** The approver registry, signed offers, lease argument and invite channel of
  `pen_pairing` had no production path and are deleted, with `humanApproval` and `leaseId` in the tool schemas. An
  approval is bound to the call, the resolved identity and the state generation, and the target is resolved again under
  the run fence. `human_approval_lease` stays for `control.run`, with its own tests for signatures, device keys, leases
  and replay.
- **A new invite is in one answer.** The receipt store and the in-memory replay keep the answer without it. The shared
  redaction rules now know Pen invite tokens and pairing links, so a stored tool result does not hold them either. The
  journal of a `goat_run` cell drops the invite before it writes the step, so a resumed cell does not get it again.
- **An approved call runs on its retry.** `machine.decommission` asks inside its handler, after the router reserved the
  `clientRequestId`. The router kept the pending answer as the result, so a retry after Approve returned it forever. A
  pending grant now releases the key. The card names the machine and says the plan in words.
- **First-time SSH host key.** Outside a person's full-access run the card shows the key's fingerprint. The approval is
  bound to that key. The agent never receives the key or its token.

## Active Branches/SHAs

| Branch | Scope | Tip |
|---|---|---|
| `feat/ctrl1-unified-owner-authority-gates-pen` | this entry | see the pull request |

## Verification Proofs

PENDING

## Independent Review

| Round | Commit | Verdict | Findings |
|---|---|---|---|
| 1 (antigravity, gemini-4-hydrogen high) | `f2174f24f8c` | FAIL | P1: invites kept in the `goat_run` journal. P1: a side chat passes the owner check. Four P2. |
| 2 (same model) | `d293c7a084e` | no P0 or P1 in the report received, which was cut off before its verdict line | Both round 1 fixes hold. Three P2, three P3. |

Round 1 answers. Both P1 are fixed with tests. The SSH review token is now withdrawn on cancellation too. Pairing tests
cover a declined phone, an unknown pairing, a settled alert and a repeated invite. `bot.update` cannot show a made-up bot
id, because an id outside the roster is refused before the card. Channel conversations are refused by their thread id, and
archived bots by the lineage check, so the capability walk is unchanged. `ssh.host_add` still holds the run fence during
the first connection, as before this change: that connection may install and join the machine.

Round 2 answers. A deletion now runs under the same run fence that checked its approval, the owner check is repeated
after the approval, and the checks also read the ceiling of the running turn and refuse an archived thread.
`thread.delete_finished` releases the fence before it deletes, so that a person can stop it midway, and it checks before each
thread that the run is live. A Decline of it holds for another choice of threads in the same run. An approval of
`project.delete` with force holds for the number of threads the card showed. The catalog text of `ssh.host_forget` names owner
bots.

## Open Gaps

1. The settings and UCP part of the policy (CTRL-3) and the Vault part (CTRL-2, #8053) land separately.
2. The catalog text of `secret.fetch` and `workflow.run` in `control_extended.json` still says that a person approves in every
   mode. CTRL-2 owns that file.
3. The full-access shortcut of the shared write gate checks the thread's mode again before it passes, without the ceiling
   of the running turn, which it read once before.
