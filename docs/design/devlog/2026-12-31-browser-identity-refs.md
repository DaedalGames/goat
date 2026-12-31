# Browser refs that outlive a ticking clock

An agent's element ref stopped working after any change of the page, so a page with a clock could not be clicked by
ref. A ref now also holds when nothing but a clock changed. Base: `141473c222`.

## Decisions

- The page script (`observe.js`) counts every change of the document, and a ref needs an unchanged count. It now leaves
  out a text of at most 200 characters in which only times such as 12:00:01 changed, each by one or two seconds,
  forward or back. Every other change counts as before, also one that is undone between two reads.
- The host (`ref_guard.rs`) compares what both reads delivered, as before. A time in a row may now differ by the seconds
  that passed since the observation, within two seconds.
- The words of the clicked element itself may not change at all, not even a time in them.
- Rows with the same words and different times are entries of a log, and their times may not change.
- An element may drift by four pixels, and a clock may change its width, because digits differ in width.
- This works for all kinds of reads, also `interactiveOnly`, which the guides recommend.
- Earlier versions left the page script alone and compared only what an observation says. Reviews failed each of them,
  because an observation leaves out much that a button acts on: the selected row of a grid, the value of a submit
  button, the text of a field, a background picture. Those pages are test cases.

## Evidence

- In real Chrome a button under a clock that ticks once a second takes a click by ref after a tick, for a full and an
  `interactiveOnly` read. It is refused without a click after each of seven other changes, four of which no observation
  shows (`a_ref_outlives_a_ticking_clock_and_no_other_change`).
- When the page script counts every change again, as in the base commit, that test fails.
- Fourteen parts of the rule were broken one at a time, ten in the host and four in the page script. The tests caught
  each one.

## Limits

- Any other live text makes all refs of the page stale, as before: "3 seconds ago", a clock without seconds, a counter,
  a new chat message. So does a clock that also changes an attribute, such as `datetime` or a style, one that draws each
  digit in an element of its own, and one that skips more than two seconds at once.
- An entry that says the same words as the one before it, with a time that differs by about the seconds that passed,
  looks like a clock. Reads with `interactiveOnly`, `query` or a scope do not deliver such a text, so there only the one
  or two seconds of the page script count.
- Desktop delivers no count, so there a change that no observation shows was not noticed before and still is not.

NOT RUN: Desktop and attached Chrome by hand.
