// Reads rows of the page, read-only. A row's whole text comes with its fields, so the host masks a secret that a
// page spreads over several cells, and the cell keeps only what is still in that text.
(function (spec) {
  const norm = (s) => String(s ?? '').normalize('NFC').replace(/\s+/g, ' ').trim();
  // What a person typed is no page text: false says that it is left out. The text around a textarea never has it.
  const editor = '[contenteditable]:not([contenteditable="false"])';
  const typed = editor + ', textarea, [role="textbox"], [role="searchbox"]';
  const textOf = (el) => (el.closest(typed) || el.querySelector(editor) ? false : norm(el.innerText));
  const linkOf = (el) => {
    const link = el.closest('a[href]') ?? el.querySelector('a[href]');
    if (!link || typeof link.href !== 'string' || !/^https?:$/.test(link.protocol) || link.username || link.password) return null;
    return link.href;
  };
  const labelOf = (el) => norm(el.getAttribute('aria-label') || el.getAttribute('alt') || el.getAttribute('title')) || null;
  const read = (el, get) => (get === 'href' ? linkOf(el) : get === 'label' ? labelOf(el) : textOf(el));
  let found;
  try {
    found = Array.from(document.querySelectorAll(spec.rows));
    for (const { selector } of spec.fields) if (selector) document.querySelector(selector);
  } catch (_) { return { status: 'invalid_selector' }; }
  const shown = found.filter((el) => el.getClientRects().length > 0);
  const rows = [];
  const bytes = new TextEncoder();
  let left = spec.maxChars;
  // Desktop refuses an answer over 64,000 bytes, and masks can make it longer.
  let room = 48000;
  for (const row of shown.slice(0, spec.maxRows)) {
    const values = spec.fields.map(({ selector, get }) => {
      const el = selector ? row.querySelector(selector) : row;
      return el ? read(el, get) : null;
    });
    const text = norm(row.innerText);
    left -= values.reduce((sum, value) => sum + (value || '').length, text.length);
    room -= bytes.encode(JSON.stringify({ text, values })).length;
    // Half a row, or half a secret, is worse than none.
    if (left < 0 || room < 0) break;
    rows.push({ text, values });
  }
  return { status: 'ok', total: shown.length, rows };
})
