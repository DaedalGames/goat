# Browser refs that outlive a ticking clock

An agent's element ref stopped working after any change of the page, so a page with a clock could not be clicked by
ref. A ref now also holds when nothing but one clock changed. Base: `296bced850`.

## Decisions

- The page script (`observe.js`) counts every change of the document, and a ref needs an unchanged count. It now leaves
  out the ticks of a clock. Every other change counts as before, also one that is undone between two reads.
- A tick is a change of a text of at most 200 characters in which only a time such as 12:00:01 changed. All of these
  must hold as well:
  - It is the only such time in the text of the document. A log shows one in each of its entries, and there another time
    is another entry.
  - It keeps up with the time that passes, forward or back, within two seconds.
  - It is not in something to click (a link, a button, a label, a field, an option, anything with a pointer cursor) or in
    a list item, a table row or an article.
- The host (`ref_guard.rs`) compares what both reads delivered, as before. One time may now differ by the seconds that
  passed since the observation, within two seconds, but not in the clicked element or in anything inside it, and not in
  one of several rows that say the same words with different times.
- An element may drift by four pixels, and a clock may change its width, because digits differ in width.
- This works for all kinds of reads, also `interactiveOnly`, which the guides recommend.
- Earlier versions left the page script alone and compared only what an observation says. Reviews failed each of them,
  because an observation leaves out much that a button acts on: the selected row of a grid, the value of a submit
  button, the text of a field, a background picture. Two versions of the page script told a clock from a live log by
  how the times change, and each still took some log for a clock. Those pages are test cases.

## Evidence

- In real Chrome a button on a page with a running clock takes a click by ref after a tick, for a full and an
  `interactiveOnly` read. It is refused without a click after each of eleven other changes, among them the next entries
  of two kinds of live log (`a_ref_outlives_a_ticking_clock_and_no_other_change`).
- When the page script counts every change again, as in the base commit, that test fails.
- Thirteen parts of the rule were broken one at a time, seven in the host and six in the page script. The tests caught
  each one.

## Limits

- Any other live text makes all refs of the page stale, as before: "3 seconds ago", a clock without seconds, a counter,
  a new chat message. So does a clock on a page that shows a second time with seconds, also the same one twice, a clock
  in a list item, a label, a shadow root or a frame of the same site, one that passes the hour where its display starts
  again, one that also changes an attribute such as `datetime` or a style, one that draws each digit in an element of its
  own, and one that skips more than two seconds at once.
- A single text outside a list or an article that says the same words as before, with a time that differs by just the
  seconds that passed, looks like a clock. An example is a page that shows only the latest event and gets one a second.
- Desktop delivers no count, so there a change that no observation shows was not noticed before and still is not.

NOT RUN: Desktop and attached Chrome by hand.
