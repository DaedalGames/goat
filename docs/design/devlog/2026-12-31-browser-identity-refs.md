# Browser refs that outlive a ticking clock

An agent's element ref stopped working after any change of the page, so a page with a clock could not be clicked by
ref. A ref now also holds when nothing but one clock changed. Base: `296bced850`.

## Decisions

- The page script (`observe.js`) counts every change of the document, and a ref needs an unchanged count. It now leaves
  out the ticks of a clock. Every other change counts as before, also one that is undone between two reads.
- A tick is a change of a text of at most 200 characters in which only a time such as 12:00:01 changed, by one or two
  seconds, forward or back. All of these must hold as well:
  - The page has one such time. It may be shown in several places, but two different times that run both count. The
    entries of a live log that uses its rows again are told apart from a clock by this.
  - It goes on from the time it showed last and keeps up with the time that passes, within two seconds.
  - It is not in something to click (a link, a button, a field, an option, anything with a pointer cursor) or in a list
    item, a table row or an article. There another time is another item.
- The host (`ref_guard.rs`) compares what both reads delivered, as before. One time may now differ by the seconds that
  passed since the observation, within two seconds, but not in the clicked element or in anything inside it, and not in
  one of several rows that say the same words with different times.
- An element may drift by four pixels, and a clock may change its width, because digits differ in width.
- This works for all kinds of reads, also `interactiveOnly`, which the guides recommend.
- Earlier versions left the page script alone and compared only what an observation says. Reviews failed each of them,
  because an observation leaves out much that a button acts on: the selected row of a grid, the value of a submit
  button, the text of a field, a background picture. The first version of the page script took a live log for a clock.
  Those pages are test cases.

## Evidence

- In real Chrome a button under a clock that ticks once a second takes a click by ref after a tick, for a full and an
  `interactiveOnly` read. It is refused without a click after each of ten other changes, among them the next entry of a
  live log (`a_ref_outlives_a_ticking_clock_and_no_other_change`).
- When the page script counts every change again, as in the base commit, that test fails.
- Fourteen parts of the rule were broken one at a time, seven in the host and seven in the page script. The tests caught
  each one. Three needed a better test case first or a second try, because the first change of the code had no effect.

## Limits

- Any other live text makes all refs of the page stale, as before: "3 seconds ago", a clock without seconds, a counter,
  a new chat message. So does a page with two running times, a clock that passes noon or midnight on a twelve-hour or
  day display, one in a list item, one that also changes an attribute such as `datetime` or a style, one that draws each
  digit in an element of its own, and one that skips more than two seconds at once.
- A single text outside a list or an article that says the same words as before, with a time that is later by just the
  seconds that passed, looks like a clock.
- Desktop delivers no count, so there a change that no observation shows was not noticed before and still is not.

NOT RUN: Desktop and attached Chrome by hand.
