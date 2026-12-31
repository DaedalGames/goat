# Browser refs that outlive unrelated page changes

An agent's element ref used to stop working after any change of the page, so a page with a clock could not be clicked
by ref. A ref now holds while the element and what it acts on stay the same. Base: `a7112752fe`.

## Decisions

- A control whose label occurs once in its document is compared with the 64 rows on each side of it and the headings
  above it.
- A control whose label repeats, such as "Delete" in a list, is compared with its own row up to the next such control,
  including what a field there shows, with everything above the first of them, and with the headings above it.
- What is ticked, selected, current or open anywhere on the page, the address, the open dialog, the frame list and all
  rows of other frames and closed shadow roots count for both.
- A time such as 12:00:01 may change by the seconds that passed since the observation, forward or back. Any other new
  time is another item. In the own row of a repeated control it may not change at all.
- A control may become enabled, but not disabled. It may move with most of the text of its document, as a scroll does,
  but not alone. That catches one toolbar shared by all rows.
- The whole page must be unchanged, as before, when the surroundings cannot tell the target apart: `interactiveOnly`,
  `query`, scoped and viewport reads, rows at the end of a truncated read, withheld or shortened words, a large picture
  without a name, equal rows, and controls inside a closed shadow root. Desktop does not say where it shortened a
  truncated read, so all its refs then need an unchanged page.
- One stale ref no longer invalidates the others. The next observation is a full one, so that it brings a new ref.
- Two plan audits and three code reviews shaped these rules. Pages on which a simpler rule clicked the wrong item are
  test cases.

## Evidence

- In real Chrome, a list under a clock that ticks once a second takes clicks by ref after a tick, and a row that was
  used again for another file is refused without a click (`a_ref_outlives_a_ticking_clock_and_never_reaches_a_recycled_row`).
- With the guard of the base commit the clock cases fail with `stale_ref`.
- Twelve rules were switched off one at a time before the last review. The table caught eleven, and the case "equal
  rows" was added for the last.

## Limits

- Filtered and scoped reads leave out what tells buttons apart, so a clock still makes their refs stale. Closing this
  needs the page script to say what it left out.
- Any other live text among the compared rows makes a ref stale, for example "3 seconds ago", a counter that follows
  typing, or a new chat message. A change in the first item of a list does so for the whole list.
- Not seen: a change more than 64 rows away from a control whose label occurs once, a title that is no heading in the
  middle of a list of equal controls, a selection or a carousel page shown only by a style, content that scrolls under
  a fixed control, text typed into a field, an image that keeps its name, and frames or ticks past the end of a
  truncated read.

NOT RUN: Desktop and attached Chrome by hand. Both use the same guard in the host.
