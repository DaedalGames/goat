# IDs of turns in tool calls and stored messages

## Goal
IDs of turns are taken out of tool calls and stored messages. Only the top-level `goatTurn` argument of a call carries one.

## Decisions
- An ID is recognised by its form, so one of another host counts too. `[goatTurn]` stands in its place. Other text and code stay as they are.
- Arguments: `Service::call`, which every tool call passes, those of code cells included. Results, errors and progress: where GOAT's
  own client tokens are taken out already.
- The caller reads a note when something was replaced. Calls inside `goat_run` code run as the thread of the call and need no ID.
- A file an agent attaches or uploads is refused when it holds an ID, because its bytes are not changed. A person may send any file.
- The line in a message for Aside says where the ID belongs.

## Verification
- `the_id_is_not_in_keys_or_approval_cards` and `code_run_records_inner_calls_emits_progress_and_redacts_secrets` cover it and fail without it.
- NOT RUN: a real Aside turn, Linux, Windows.
