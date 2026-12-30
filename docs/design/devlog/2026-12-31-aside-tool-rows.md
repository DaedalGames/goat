# Aside tool rows: results, garbage tools, labels, images

## Goal
Tool calls of a local Aside turn read like those of other agents: each result under its own call, no invented
tools, real arguments, GOAT calls recognised, images shown where that is safe.

## Source decision (2026-12-31, CLI 2.26.1224.1830)
No official, documented, structured live source exists for a local turn. `exec --json` and `session resume --json`
print one object at the end. The `exec` tool of `aside mcp` declares no steps and takes no model, effort or
permission. Remote Control needs a plan, a sign-in and a relay, and stays as it is. So the bridge keeps reading stderr.

## What the CLI prints (own recordings, nine turns, two models)
- A call is an empty line and `name(key: value, ...) [id]`. Values are JavaScript literals. Long strings are joined
  with `+`, and further lines are indented. Only the first call of a turn has no id. After a message sent into a
  running turn, the next call had one.
- A result is an empty line and ` > text`, written at once. It names no call, and its further lines have no mark.
- All calls of a step are printed before its results, and the results in the order of their calls. A call that printed
  nothing has no result at all.
- A thought starts with `Thinking: ` on the line after a result, without an empty line. It arrives in pieces and may
  hold empty lines.
- Consecutive calls start less than 5 ms apart (one step, 269 pairs) or more than a second apart (the next step,
  15 pairs), with nothing between.

## Decisions
1. Only a line after a pause of 100 ms can end a result. Output therefore starts no tool, thought, error or session.
2. A step of one call owns what is printed. Results of several calls go to them by order only when there are as many
   lines that look like a result as calls, each one surely starts a write, and none is a text that only another tool
   prints. The start of a write is sure when it starts a read and the read before it ended with a line and held less
   than 8 KiB. A pipe can join writes, which costs a row its owner but gives it no wrong one.
3. In every other case the calls end without a result, and one neutral row names them and shows the text.
4. A later call without an id is prose inside a thought. Elsewhere it means that the format changed: the rest of the
   turn is shown neutrally, and that is logged once. A turn that got a message meanwhile may hold such a call.
5. The first session line counts, and only before the first call or answer text. A later one is ignored and logged
   without its value.

## Known limits
- Parallel rows close together, when the last result is in or at the next step. GOAT writes a row once, so a result is
  not shown before its owner is certain.
- Parallel results printed right after each other often reach the bridge in one read, and are then shown neutrally. So
  are steps in which one call printed nothing, or in which an output holds an empty line followed by ` > `.
- If the bridge is stopped for longer than a model step takes, a call can be read as text of the result before it.

## Verification
- Two turns recorded together with the CLI's own event log, which names the owner of each result (32 calls, two models,
  prompts made of difficult cases). The first finished update of a row counts.

  | bridge | right | neutral | wrong | never finished | invented tools |
  |---|---|---|---|---|---|
  | before | 0 | 0 | 12 | 20 | 10 |
  | after | 12 | 20 | 0 | 0 | 0 |

  Of the 20 neutral calls, 6 stand beside a call that printed nothing and 14 beside an output with a line that looks
  like a result.
- A fake CLI with known owners, 1,076 calls: 1, 2, 3 or 20 at once, empty results, results of 16 KiB to 260 KiB, outputs that
  imitate results also exactly where a pipe is full, and a bridge stopped for up to 400 ms. None wrong, none invented.
  Without the check for the start of a write 76 were wrong, without the 8 KiB rule 8.
- `cargo test --locked -p goat2-aside-acp` and clippy with `-D warnings`: exit 0.

NOT RUN: a newer CLI, Windows, Linux.

## More certain starts (change after the first PR)
Measured on ordinary turns (19 calls, three to seven at once, one of them slow): 10 right, 9 neutral, none wrong. Two
writes had ended up in one read, and a file of 16 KiB counted as a full pipe.
1. A thread of its own reads stderr and notes the time of each read. With 10 to 20 microseconds between two writes it
   keeps nearly all of them apart, a task does so for a few.
2. On macOS a full pipe holds a power of two. Of 11,827 reads that ended inside a write, each had a multiple of 512
   bytes. So only such a read may be followed by the rest of a write. Elsewhere the bound of 8 KiB stays.
3. Results go to their calls when the certain starts are as many as the calls. A line that only looks like a start is
   then text of the result before it.

Same turns after it: 38 of 38 right in two runs. Turns with the CLI's event log: 26 right, 6 neutral, none wrong; the
6 stand beside a call that printed nothing. The fake CLI, 1,076 calls: none wrong.

NOT RUN: Windows, Linux.
