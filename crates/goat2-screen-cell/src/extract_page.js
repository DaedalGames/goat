// Reads rows of the page, read-only. A row's whole text comes with its fields, so the host masks a secret that a
// page spreads over several cells, and the cell keeps only what is still in that text.
// The answer has no names of its own: Desktop masks names like texts.
(function (spec) {
  const norm = (s) => String(s ?? '').toWellFormed().normalize('NFC').replace(/\s+/g, ' ').trim();
  const part = (s, from, length) => s.slice(from, from + length).replace(/^[\uDC00-\uDFFF]|[\uD800-\uDBFF]$/g, '');
  // What a person typed is no page text. The text around an input or textarea never has it.
  const editor = ['[contenteditable]:not([contenteditable="false"])', '[role="textbox"]', '[role="searchbox"]']
    .map((kind) => kind + ':not(input, textarea)').join();
  // false says that a value is left out.
  const textOf = (el) => (el.closest(editor + ', textarea') || el.querySelector(editor) ? false : norm(el.innerText));
  const linkOf = (el) => {
    const link = el.closest('a[href]') ?? el.querySelector('a[href]');
    if (!link || typeof link.href !== 'string' || !/^https?:$/.test(link.protocol) || link.username || link.password) return null;
    return link.href.length <= 2000 && link.href;
  };
  const labelOf = (el) => {
    const label = norm(el.getAttribute('aria-label') || el.getAttribute('alt') || el.getAttribute('title'));
    return label.length <= 1000 && (label || null);
  };
  const read = (el, get) => (get === 'href' ? linkOf(el) : get === 'label' ? labelOf(el) : textOf(el));
  // A row can have no box of its own (display: contents).
  const isShown = (el) => {
    const inside = document.createRange();
    inside.selectNodeContents(el);
    return el.getClientRects().length > 0 || inside.getClientRects().length > 0;
  };
  let found;
  try {
    found = Array.from(document.querySelectorAll(spec.rows));
    for (const { selector } of spec.fields) if (selector) document.querySelector(selector);
  } catch (_) { return ['invalid_selector']; }
  const shown = found.filter(isShown);
  const rows = [];
  const bytes = new TextEncoder();
  let left = spec.maxChars;
  // Desktop refuses an answer over 64,000 bytes, and masks can make it longer.
  let room = 48000;
  for (const row of shown.slice(0, spec.maxRows)) {
    const text = norm(row.innerText);
    // Desktop cuts a text over 4096 characters. Pieces overlap, so one has a value of 1000 with 1200 characters on each side.
    let pieces = [];
    for (let at = 0; at === 0 || at + 2400 < text.length; at += 1200) pieces.push(part(text, at, 3600));
    const cut = [];
    const values = spec.fields.map(({ selector, get }, index) => {
      const el = selector ? row.querySelector(selector) : row;
      const value = el ? read(el, get) : null;
      cut[index] = get === 'text' && value !== false && value !== null && value.length > 1000;
      return cut[index] ? part(value, 0, 1000) : value;
    });
    const texts = values.filter((value, index) => value && spec.fields[index].get === 'text');
    pieces = pieces.filter((piece) => texts.some((value) => piece.includes(value)));
    // For each field how many pieces have its value, as a letter: a digit could look like part of a number to a mask.
    const marks = values.map((value, index) =>
      String.fromCharCode((cut[index] ? 65 : 97) + Math.min(25, pieces.filter((piece) => piece.includes(value)).length))).join('');
    const answer = [pieces, values, marks];
    left -= values.reduce((sum, value) => sum + (value || '').length, 0);
    room -= bytes.encode(JSON.stringify(answer)).length;
    // Half a row is worse than none.
    if (left < 0 || room < 0) break;
    rows.push(answer);
  }
  return ['ok', shown.length > rows.length, shown.length, rows];
})
