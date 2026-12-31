# Browser refs that outlive a ticking clock

An agent's element ref stopped working after any change of the page, so a page with a clock could not be clicked by
ref. A ref now also holds when nothing but a clock changed. Base: `a7112752fe`.

## Decisions

- The guard compares everything the read delivered: words, links, states, field values, order, frames, dialog, address
  and places. Only the counter of DOM changes may differ, and clocks may have moved.
- A clock is a time such as 12:00:01 that moved by the seconds that passed since the observation, forward or back,
  within two seconds. Another row with the same words and another time makes both entries of a log, which may not change.
- The words of the clicked element itself may not change at all, not even a time in them.
- An element may drift by four pixels, because the digits of a clock differ in width.
- When the read left something out, the counter counts as before and a clock still makes refs stale. This applies to
  `interactiveOnly`, `query`, scoped, viewport and truncated reads, withheld or shortened words, and pictures of 40
  pixels or more without a name.
- An earlier version compared only the rows around the target, so that a ref would hold through more kinds of change.
  Each review found another page on which it clicked the wrong item, such as a dropdown that changed from staging to
  production. It was replaced by the rule above. Those pages are test cases.

## Evidence

- In real Chrome, a list under a clock that ticks once a second takes a click by ref after a tick, and a row that was
  used again for another file is refused without a click (`a_ref_outlives_a_ticking_clock_and_never_reaches_a_recycled_row`).
- With the rule of the base commit the clock cases and the test in real Chrome fail with `stale_ref`.
- Twelve parts of the rule were switched off one at a time. The table of cases caught each one.

## Limits

- Any other live text makes all refs of the page stale, as before: "3 seconds ago", a clock without seconds, a counter,
  a new chat message, text that the agent typed itself, and a scroll.
- An event that says the same words as the one before it, with a time later by just the seconds that passed, looks like
  a clock.
- Not seen on a page that was read whole, although the counter used to catch it: a selection shown only by a style, and
  another image under the same name or without a name below 40 pixels.

NOT RUN: Desktop and attached Chrome by hand. Both use the same guard in the host.
