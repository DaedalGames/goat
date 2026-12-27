# JSON code size in goat2-host

Research for removing JSON machine code from goat2-host without a wire change. Subject: Nightly .4, commit 4dce056b7f4a, macOS arm64,
thin LTO, 303.28 MB of machine code. The prototype diff is based on 4bd4fa0f998. Work class of the pilot: C3 (many host crates, no
wire change). It becomes C4 if a derive in the contracts changes.

Labels: **measured** (counted in a binary), **simulated** (an entry point is cut from the call graph of the shipped binary and the code
that becomes unreachable is added up), **source** (read in the code), **inferred**.

## Method

- The shipped binary was matched to its dSYM by UUID. The call graph comes from branch, address and pointer references in the machine code.
  Type names come from the serde text "struct X with N elements".
- The dSYM has no line tables: its DWARF sections are empty (measured). It holds symbols only.
- A simulation does not see changes in inlining, and it does not count unwind tables or constants, which shrink too.

## 1. What causes the 42.9 MB of buffering code

- 41.30 MB is the owned buffer of internally tagged enums (tag = "..."). Untagged is 0.74 MB and flatten 0.32 MB (measured).
- 34.3 MB of the 42.9 MB is reached only through HostFrame, CommandValue and ClientFrame (simulated). 8.58 MB is left without them.

| Root | Attribute | All code that goes with its decoders | Of it buffering |
|---|---|---:|---:|
| HostFrame with CommandValue | tag = "type" | 62.01 MB | 28.32 MB |
| ClientFrame | tag = "type" | 7.82 MB | 5.19 MB |
| TurnItemBody | tag | 2.57 MB | 1.41 MB |
| LogEvent | tag | 2.48 MB | 1.59 MB |
| TurnItem | flatten | 0.43 MB | 0.21 MB |
| Command | tag | 0.36 MB | 0.25 MB |
| RaftReply | tag, content | 0.33 MB | 0.20 MB |

The three frame types together are 70.98 MB. Rows from TurnItemBody down are what is left after those three are gone.

## 2. Copies per type, and why

| Type | Input | Copies | Where |
|---|---|---:|---|
| HostFrame, with CommandValue inside | text or Value into the serde buffer | 6 | one per crate that awaits the peer round trip, plus mesh and ws |
| CommandValue | serde_json::Value | 4 | host-core, host-mesh, host-ports, host-ws |
| CommandValue | stored JSON text | 2 | command_receipts.rs, the remote dispatch state file |
| ClientFrame | text or Value into the serde buffer | 2 | host-mcp-dispatch, host-ws |

Each CommandValue copy reaches 4.5 to 5.0 MB (measured). No reader, ContentRef or borrowed copy of these three types was found.

Two causes (source):

1. serde code is generic, so each crate that names the type compiles the whole tree again.
2. The body of a non-generic async fn is compiled again in each crate that awaits it. client/round_trip.rs in goat2-host-peer decodes a
   whole HostFrame only to recognise a ping. Every crate that awaits it gets the tree.

Call sites that need one variant: round_trip.rs, mux_conn.rs and ws/remote_app.rs (ping), hello.rs (mesh_hello), ws/peer/rpc.rs and
ws/peer/mux.rs (pong). Every other site can call one shared function.

## 3. Is Deserialize needed

- HostFrame: yes, only for links to other machines (remote_links.rs, ws/remote_*). goat2 (the CLI) and the phone core also decode it.
- CommandValue: yes, for answers of other machines, for stored command receipts and for the remote dispatch state file.
- ClientFrame: yes, for each client and peer socket, and in offload.rs and extra_dispatch_pr_search.rs.
- goat2-client-core has no symbol in goat2-host (measured), so the phone core costs the host nothing.
- No derive on these three types can go. Unused derives on other types were not surveyed. The linker already drops unused ones.

## 4. Writing JSON

16.6 MB by this count (the brief says 16.3). Writers of the three frame types are 8.77 MB (simulated).

- ClientFrame has 10 writers of 110 to 142 KB, 6 to text and 3 to Value plus one small wrapper. The text ones follow the peer round trip.
- CommandValue has 3 to text and 3 to Value. HostFrame has 1 to text and 2 to Value.
- One text and one Value writer per type removes 6.11 MB: ClientFrame 2.53, CommandValue 2.56, HostFrame 0.40, the rest shared (simulated).

## Candidates

| | Change | goat2-host, simulated |
|---|---|---:|
| S1 | One-variant probes for ping and mesh_hello in host-peer and mux_conn.rs | 26.31 MB |
| S2 | S1 and the shared functions outside goat2-host-ws (the diff in this branch) | 32.19 MB |
| S3 | S2 and goat2-host-ws on the same functions | 48.13 MB |
| S4 | S3 and one text decoder for stored receipts and the state file | 51.43 MB |
| S5 | S4 with CommandValue read through the HostFrame decoder | 59.07 MB |
| W1 | One text and one Value writer per frame type | 6.11 MB |
| E1 | A type-erased decoder inside Deserialize of the three types | not measured |

S1 to S5 add up step by step. W1 is separate. Work that stops async bodies from being compiled per crate removes part of the same code,
so its saving and S1 must not be added.

## Prototype

Nine small crates call the decoders and writers in the same pattern as the host, with the release profile, the same Cargo.lock, Rust 1.95 and
thin LTO.

| Variant | Machine code | Stripped file |
|---|---:|---:|
| No frame calls | 370,624 B | 573,824 B |
| Baseline, as the host calls them today | 87,426,144 B | 112,877,856 B |

The baseline has 12 CommandValue decoders and 6 HostFrame trees, as the shipped host does (measured). A small binary does not give the
saving in goat2-host.

## Semantic risks

All from source, none tested yet.

- S1 to S4 call the same derives. Unknown and duplicate fields, missing or null, number ranges, deny_unknown_fields and error text stay.
- The probes keep the whole-text parse, the buffer and the recursion limit. A text that is a broken frame of another type is "not a ping" in
  both forms.
- S5 is different: a missing-field or type error can carry other text, and the buffer accepts an empty map as a unit value where Value does
  not. Every call site drops that text today. Stored text would become a Value first, so a duplicate key would no longer be refused.
- E1 needs a new dependency (erased-serde) and edits in subscribe.rs, and serde_json error positions may change.
- Frame size limits are checked before decoding and do not change.

## Verification

- NOT RUN: every candidate build of the prototype (probe, shared functions, S5, W1, E1, opt-level "s" on the contracts).
- NOT RUN: cargo check, clippy and tests of the worktree diff. It has never been compiled.
- NOT RUN: tests/wire_decode_equivalence.rs (named ping and mesh_hello cases, all host_frame and client_frame fixtures, valid and invalid, with field mutations, duplicate
  keys, depth 100 to 200 and number edges).
- NOT RUN: decode time and memory. NOT RUN: Linux and Windows. NOT RUN: a full goat2-host build, out of scope here.

## State and next steps

Checkpoint commit, never compiled. S2 is the pilot and is not for v0.1.0. S3 waits for the lanes that now edit goat2-host-ws.

Order once builds are allowed: compile and clippy for the changed crates, the equivalence test, the S1 and S2 prototype builds, decode
timing, then S5 as a measurement only.
