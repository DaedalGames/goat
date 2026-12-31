// Structured reads of repeated page parts: tab.extract().
const __EXTRACT_PAGE_FN = __EXTRACT_PAGE.slice(__EXTRACT_PAGE.indexOf('(function'));
const __EXTRACT_GETS = ['text', 'href', 'label'];
const __extractFields = (given) => {
  const entries = Object.entries(given ?? { text: {}, href: { get: 'href' } });
  if (entries.length === 0 || entries.length > 12) throw __locatorProblem('extract takes 1 to 12 fields');
  return entries.map(([name, field]) => {
    if (!/^[A-Za-z][\w-]{0,39}$/.test(name)) throw __locatorProblem('A field name is a letter and up to 39 letters, digits, _ or -');
    const { selector, get = 'text' } = typeof field === 'string' ? { selector: field } : __only('extract field ' + name, field, ['selector', 'get']);
    if (!__EXTRACT_GETS.includes(get)) throw __locatorProblem('get is ' + __EXTRACT_GETS.join(', '));
    if (selector !== undefined && (typeof selector !== 'string' || selector.trim() === '')) throw __locatorProblem('The selector of ' + name + ' is a CSS selector inside the row');
    return { name, get, ...(selector === undefined ? {} : { selector }) };
  });
};
const __extractLimit = (name, value, most) => {
  if (!Number.isInteger(value) || value < 1 || value > most) throw __locatorProblem(name + ' is a whole number from 1 to ' + most);
  return value;
};
// Reads repeated rows as plain objects. The host masks secrets in what the page answers, a row's whole text included.
const __extractRows = async (tab, call, given) => {
  if (!tab) throw new ScreenError('unsupported', 'extract is only available on tabs.', true);
  const options = __only('extract options', given, ['rows', 'fields', 'maxRows', 'maxChars']);
  if (typeof options.rows !== 'string' || options.rows.trim() === '')
    throw __locatorProblem('extract needs rows: a CSS selector that matches each row');
  const fields = __extractFields(options.fields);
  const spec = {
    rows: options.rows,
    fields: fields.map(({ selector, get }) => ({ selector, get })),
    maxRows: __extractLimit('maxRows', options.maxRows ?? 50, 200),
    maxChars: __extractLimit('maxChars', options.maxChars ?? 20000, 48000),
  };
  const answer = await call('tab_evaluate', { expression: __EXTRACT_PAGE_FN + '(' + __safeStringify(spec) + ')' });
  const read = answer ? answer.result : undefined;
  if (read && read.status === 'invalid_selector') throw __locatorProblem('extract got an invalid CSS selector');
  if (!read || read.status !== 'ok' || !Array.isArray(read.rows) || answer.truncated === true)
    throw new ScreenError('unknown_outcome', 'extract got no whole answer from the page. It only reads, so try again with fewer rows.', false);
  let withheld = 0;
  const rows = read.rows.map((row) => Object.fromEntries(fields.map(({ name, get }, index) => {
    const value = row.values[index];
    // Text that is not in the masked text of its row is hidden on the page or part of a secret.
    if (value !== false && (value === null || get !== 'text' || row.text.includes(value))) return [name, value];
    withheld += 1;
    return [name, null];
  })));
  return { rows, total: read.total, truncated: read.total > rows.length, ...(withheld > 0 ? { withheld } : {}) };
};
