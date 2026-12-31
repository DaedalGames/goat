# Browser refs that outlive unrelated page changes

An agent's element ref used to stop working after any change of the page, so a page with a clock could not be clicked
by ref. A ref now holds while the element and what it acts on stay the same. Base: `a7112752fe`.

## Decisions

- `ref_guard.rs` compares the target with the rows around it. On each side these reach to the next row with the same
  label, the next heading that occurs once, the end of the page, or 64 rows. The target's own container rows, its
  contents and the dialog around it count too, and so does everything ticked or selected on the page.
- The whole page must be unchanged, as before, when the surroundings cannot tell the target apart: `interactiveOnly`
  and `query` reads, scoped, viewport and truncated reads that end next to the target, withheld or shortened words,
  a large picture without a name, closed shadow roots, and equal rows.
- For a control whose label occurs once, times such as 12:00:01 around it are ignored, and it may move at most 4 px
  against its surroundings. That catches one toolbar shared by all rows.
- One stale ref no longer invalidates the others. The next observation is a full one, so that it brings a new ref.
- Two independent plan audits shaped these rules. They found pages on which comparing only the label, only the nearest
  rows or only up to the next heading would have clicked the wrong item. Each of them is a test case.

## Evidence

- In real Chrome, a list under a clock that ticks once a second takes clicks by ref after a tick, and a row that was
  used again for another file is refused without a click (`a_ref_outlives_a_ticking_clock_and_never_reaches_a_recycled_row`).
- With the guard of the base commit the clock cases fail with `stale_ref`.

## Limits

- A read with `interactiveOnly` or `query` leaves out the text that tells buttons apart, so a clock still makes its refs
  stale. Closing this needs the page script to say what it left out.
- Other live text next to a target, such as "3 seconds ago", makes its ref stale.
- Not seen: text more than 64 rows away from a control whose label occurs once, a selection shown only by a style,
  a changed value of a field next to such a control, and an image that keeps its name.

NOT RUN: Desktop and attached Chrome by hand. Both use the same guard in the host.
