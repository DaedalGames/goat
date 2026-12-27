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
| S5 | S4 with CommandValue read through the HostFrame decoder (dropped, see below) | 59.07 MB |
| W1 | One text and one Value writer per frame type | 6.11 MB |
| E1 | A type-erased decoder inside Deserialize of the three types | not measured |

S1 to S5 add up step by step. W1 is separate. Work that stops async bodies from being compiled per crate removes part of the same code,
so its saving and S1 must not be added.

S1 to S5 above are simulated on the .4 profile (opt-level 3 for most crates). The prototype below uses the profile of #7532.

## Prototype

Nine small crates call the decoders and writers in the host's pattern: 6 HostFrame trees, 4 CommandValue decoders from Value, 2 from
stored text, 2 for ClientFrame. Same Cargo.lock, thin LTO, Rust 1.95, macOS arm64. Each variant links its own copy of the contracts
crate that holds only its own code. All measured.

| Variant | Machine code | Stripped file | tar.gz | HostFrame / CommandValue / ClientFrame copies |
|---|---:|---:|---:|---|
| Base | 77,937,348 | 109,620,864 | 33,967,724 | 6 / 12 / 2 |
| S1 | 52,641,508 | 75,078,144 | 23,252,202 | 2 / 8 / 2 |
| S2 | 24,012,100 | 35,151,008 | 10,795,443 | 1 / 3 / 1 |

A small binary does not give the saving in goat2-host.

In S2 the call sites that stand for goat2-host-ws are unchanged, and their copies are gone too. Inferred reason: at opt-level "s" rustc
lets a crate reuse generic code that a crate it depends on has already compiled, and the shared functions put the decoders into
goat2-contracts. At opt-level 3 that sharing is off.

## Equivalence

tests/wire_decode_equivalence.rs compares each shared function with the direct call, on all host_frame and client_frame fixtures,
valid and invalid, with one field at a time replaced, removed or added.

- Full sweep on 2026-12-27, 598 s in a dev build: 875,460 comparisons for the 7 shared decoders, same value or same error text each time.
- The ping, pong and mesh_hello probes: 1,741 texts and 35 named cases, same outcome as decoding the whole frame.
- The default run takes every 7th mutation. GOAT2_WIRE_DECODE_FULL=1 runs all of them. Run that before a release.

## Why S5 is dropped

S5 read a CommandValue through the HostFrame decoder to save its second copy. The test found input that is refused today and that S5
accepts: a stopAgents target with "kind": 0. The buffer behind a serde tag also takes a number as a variant index, and a decoder that reads a
Value does not. S5 would widen what the wire accepts, so it does not ship.

## Decode time

Medians of two runs on this Mac, macOS arm64, load about 5.

| Input | Today | S2 |
|---|---:|---:|
| Ping, 47 B | 132 ns | 85 to 88 ns |
| Peer answer of 10.6 KB, checked for a ping | 15.4 to 15.8 us | 15.6 to 16.0 us |
| card_changed, 512 B | 1.43 to 1.47 us | 1.39 to 1.43 us |
| command_result, 10.6 KB | 38.7 to 45.3 us | 34.7 to 39.0 us |
| CommandValue from Value, 10.6 KB, with the clone of the input | 34.7 to 37.7 us | 34.6 to 35.2 us |

Only the ping differs beyond the noise. Memory was not measured.

## Risks that stay

- The shared functions call the same derives, so fields, null, number ranges, deny_unknown_fields and error text stay.
- The probes keep the whole-text parse, the buffer and the recursion limit.
- Frame size limits are checked before decoding and do not change.
- A new crate that decodes one of these types directly can bring a copy back, above all where opt-level is 3 (goat2-host-cli).

## goat2-host with and without S2

Measured at 63a93524486 (S2 on origin/goat2 fb11b89e2e2), macOS arm64, with the arguments, path remapping and deployment target of the macOS
release leg and profile.release.build-override.strip = "none". "Without" puts the files S2 changes back to fb11b89e2e2 at the same HEAD. No line
tables, not signed.

Thin LTO, the macOS release setting.

| | Without S2 | With S2 | Change |
|---|---:|---:|---:|
| File | 301,414,736 | 291,865,056 | -9,549,680 (-3.2%) |
| tar.gz | 112,924,741 | 109,983,939 | -2,940,802 (-2.6%) |
| __text | 203,610,084 | 197,093,160 | -6,516,924 (-3.2%) |
| __eh_frame | 33,360,312 | 31,851,652 | -1,508,660 (-4.5%) |
| __gcc_except_tab | 14,795,472 | 14,381,932 | -413,540 (-2.8%) |
| __unwind_info | 5,416,888 | 5,234,160 | -182,728 (-3.4%) |

CARGO_PROFILE_RELEASE_LTO=false, the setting of the Linux and Windows nightlies, built here on macOS.

| | Without S2 | With S2 | Change |
|---|---:|---:|---:|
| File | 323,053,280 | 313,418,160 | -9,635,120 (-3.0%) |
| tar.gz | 122,814,925 | 119,485,521 | -3,329,404 (-2.7%) |
| __text | 211,368,128 | 205,452,660 | -5,915,468 (-2.8%) |
| __eh_frame | 36,034,508 | 34,502,680 | -1,531,828 (-4.3%) |
| __gcc_except_tab | 23,115,072 | 22,222,660 | -892,412 (-3.9%) |
| __unwind_info | 6,168,528 | 5,940,144 | -228,384 (-3.7%) |

S2 saves far less than the simulation and the prototype said. The profile of #7532 had already merged most copies (measured, functions
that name the type or a field only it has):

| | .4 | #7532 without S2 | #7532 with S2 |
|---|---:|---:|---:|
| Functions that touch a CommandValue field (decoders and writers) | 18 | 7 | 7 |
| ThreadCard | 17 | 6 | 6 |
| BotProfile | 14 | 4 | 4 |

At opt-level "s" a crate reuses the generic code of the crates it depends on. In the host most users of these types sit above
goat2-host-peer and share its copies. In the prototype the crates stand side by side and cannot share, so its base had copies the host no
longer has. What S2 still removes is mainly the second ClientFrame decoder and its closed frame structs.

## Verification

At 63a93524486 (S2 on origin/goat2 fb11b89e2e2), macOS arm64, dev build, 4 test threads.

- PASS: cargo clippy --all-targets -D warnings for goat2-contracts, host-peer, host-mesh, host-ports, host-core and host-mcp-dispatch.
- PASS: the equivalence test, short form and full sweep.
- Test suites of the same six crates: 4,091 passed, 3 failed, 9 ignored.
  - roundtrip.rs normalize_reader_inputs and canonical_and_derived_round_trip_and_validate fail on fb11b89e2e2 without S2 too. The settings
    now hold browserCaptureRedaction (#7495) and two fixtures do not.
  - force_stop_answers_when_the_engine_never_stops (host-mcp-dispatch) failed once in the full run, see below.
- NOT RUN: Linux and Windows builds, memory, a run of the built goat2-host, the other crates' suites.

## Possible timing flake

mcp::thread_groups::tests::force_stop_answers_when_the_engine_never_stops in goat2-host-mcp-dispatch, all runs on 2026-12-27 with 4 test
threads:

| Run | Code | Result |
|---|---|---|
| Suites of six crates | S2 | Failed: status "pending", expected "stopped" (thread_groups_tests.rs:193) |
| Alone, 3 runs | S2 | 3 passed |
| Alone, 3 runs | fb11b89e2e2 without S2 | 3 passed |
| Whole suite of the crate | S2 | Passed, 845 of 845 |

The test runs on paused time. The cause was not looked for, and the whole suite was not run without S2, so "flake" is a reading of these runs
and not a proof.

## Decision and next steps

- S2 is parked until v0.1.0 has shipped. The branch is a backup without a pull request.
- S3 and S4 are dropped as size work. S2 saves about 3% in both LTO modes, most of the copies S3 and S4 aimed at are gone since #7532, and fat LTO
  may take part of what is left.
- After the release: merge goat2, run the tests again and confirm that the two roundtrip.rs tests pass (reported fixed by #7519, in #7547).
  Then measure one S2 pair with fat LTO if that ships.
- S2 gets a pull request only if it still saves a worthwhile amount on Windows or with fat LTO.
