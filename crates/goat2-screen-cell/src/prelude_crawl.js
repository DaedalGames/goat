// tab.crawl(): reads the pages of one site, one after the other, by following its links.
const __CRAWL_PAGE_FN = __CRAWL_PAGE.slice(__CRAWL_PAGE.indexOf('(function')).replace(/^ +(\/\/.*\n)?/gm, '');
const __crawlUrl = (given) => {
  const parts = /^(https?):\/\/([^/?#@\s]+)([^#\s]*)/i.exec(typeof given === 'string' ? given.trim() : '');
  if (!parts) throw __locatorProblem('urls are http or https addresses');
  return { url: parts[1].toLowerCase() + '://' + parts[2].toLowerCase() + (parts[3] || '/'), host: parts[2].toLowerCase() };
};
// The same page with and without a slash at its end or www, and over http and https.
const __crawlKey = (url) => url.replace(/^https?:\/\/(www\.)?/i, '').replace(/#.*$/, '').replace(/\/(?=\?|$)/, '');
const __crawlOptions = (tab, given) => {
  if (!tab) throw new ScreenError('unsupported', 'crawl is only available on tabs.', true);
  const options = __only('crawl options', given, ['urls', 'links', 'match', 'rows', 'fields', 'maxPages', 'maxDepth', 'maxChars', 'waitMs', 'from']);
  const { links = 'a[href]', match, rows, from, waitMs = 3000, maxDepth = 2 } = options;
  if (typeof links !== 'string' || links.trim() === '') throw __locatorProblem('links is the CSS selector of the links to follow');
  const parts = match === undefined ? [''] : [match].flat();
  if (parts.length === 0 || !parts.every((part) => typeof part === 'string' && (part !== '' || match === undefined))) throw __locatorProblem('match is a part of the address, or a list of them');
  if (!Number.isInteger(maxDepth) || maxDepth < 0 || maxDepth > 10) throw __locatorProblem('maxDepth is a whole number from 0 to 10');
  if (!Number.isInteger(waitMs) || waitMs < 0 || waitMs > 10000) throw __locatorProblem('waitMs is a whole number from 0 to 10000');
  if (rows === undefined && options.fields !== undefined) throw __locatorProblem('fields needs rows: a CSS selector that matches each row');
  if (from !== undefined && (!from || ![from.pages, from.queue, from.skipped, from.hosts].every((list) => Array.isArray(list) && list.length <= 2000)))
    throw __locatorProblem('from is what an earlier crawl returned');
  if (from !== undefined && options.urls !== undefined) throw __locatorProblem('from goes on with its own addresses, so leave out urls');
  const urls = options.urls === undefined ? [] : [options.urls].flat();
  if (urls.length > 50) throw __locatorProblem('urls takes at most 50 addresses');
  return {
    links, waitMs, maxDepth, from, starts: urls.map(__crawlUrl),
    fits: (url) => parts.some((part) => url.includes(part)),
    list: rows === undefined ? undefined : __rowOptions(tab, 'crawl', { rows, fields: options.fields }, []),
    maxPages: __extractLimit('maxPages', options.maxPages ?? 10, 20), maxChars: __extractLimit('maxChars', options.maxChars ?? 2000, 20000),
  };
};
// The pages found so far. Each address is looked at once.
const __crawlState = ({ from, starts }) => {
  const state = { pages: [], queue: [], skipped: [], hosts: [], ...from };
  for (const name of ['pages', 'queue', 'skipped', 'hosts']) state[name] = Array.from(state[name]);
  const seen = new Set([...state.pages, ...state.queue, ...state.skipped].map(({ url }) => __crawlKey(String(url))));
  state.skip = (url, reason) => { if (state.skipped.length < 200) state.skipped.push({ url, reason }); };
  state.isNew = (url) => !seen.has(__crawlKey(url)) && seen.add(__crawlKey(url)) && true;
  state.add = (url, depth) => {
    if (state.queue.length < 1000 && state.isNew(url)) state.queue.push({ url, depth });
  };
  for (const { url, host } of starts) {
    state.add(url, 0);
    if (!state.hosts.includes(host)) state.hosts.push(host);
  }
  return state;
};
const __crawlLook = async (call, { links, waitMs }) => {
  const expression = __CRAWL_PAGE_FN + '(' + __safeStringify({ links, waitMs, maxLinks: 300 }) + ')';
  const answer = await call('tab_evaluate', { expression });
  const [status, url, title, found] = answer && Array.isArray(answer.result) ? answer.result : [];
  if (status === 'invalid_selector') throw __locatorProblem('crawl got an invalid CSS selector in links');
  if (status !== 'ok' || typeof url !== 'string') throw new ScreenError('evaluation_failed', 'The page gave no answer.', false);
  return { url, title: typeof title === 'string' ? title : '', found: Array.isArray(found) ? found : [] };
};
// The HTTP status of the page, or 0. The list of requests has it, with addresses that lack their query.
const __crawlStatus = async (call, url) => {
  const bare = (address) => String(address).replace(/[?#].*$/, '');
  const { entries } = (await call('tab_network', { resourceType: 'document', limit: 20 }).catch((error) => {
    if (error instanceof ScreenError && ['redaction_refused', 'unsupported', 'unsupported_op'].includes(error.code)) return undefined;
    throw error;
  })) ?? {};
  const own = Array.isArray(entries) ? entries.filter((entry) => entry && bare(entry.url) === bare(url)) : [];
  return Number(own.at(-1)?.status) || 0;
};
const __crawlContent = async (call, { list, maxChars }) => {
  if (list === undefined) {
    const { text, truncated } = (await call('read_page', { maxChars })) ?? {};
    return { text: typeof text === 'string' ? text : '', ...(truncated === true ? { truncated } : {}) };
  }
  const { rows, more } = await __readRows(call, 'crawl', list.fields, { rows: list.options.rows, maxRows: 100, maxChars: 20000 });
  return { rows: rows.map(({ row }) => row), ...(more ? { truncated: true } : {}), ...__withheldIn(rows) };
};
// Reads the page that is open. Answers why the crawl has to end, or undefined.
const __crawlPage = async (call, state, options, { url: asked, depth }) => {
  const { url, title, found } = await __crawlLook(call, options);
  const { host } = __crawlUrl(url);
  // A start address can lead to the same site with or without www.
  if (depth === 0 && state.hosts.some((known) => known.replace(/^www\./, '') === host.replace(/^www\./, '')) && !state.hosts.includes(host)) state.hosts.push(host);
  if (!state.hosts.includes(host)) return state.skip(asked, 'other_host');
  const http = await __crawlStatus(call, url);
  if (http === 429 || http === 503) return 'rate_limited';
  if (http >= 400) return state.skip(asked, 'http_' + http);
  if (__crawlKey(url) !== __crawlKey(asked) && !state.isNew(url)) return undefined;
  state.pages.push({ url, depth, title, ...await __crawlContent(call, options) });
  if (depth >= options.maxDepth) return undefined;
  for (const [to, kind] of found) {
    // An address with a masked part leads nowhere.
    if (typeof to !== 'string' || /redacted/i.test(to) || !state.hosts.includes(__crawlUrl(to).host) || !options.fits(to)) continue;
    if (kind === '') state.add(to, depth + 1);
    else if (state.isNew(to)) state.skip(to, kind);
  }
  return undefined;
};
// These say something about one page. Any other error ends the crawl, such as a person taking the tab, a sign-in page or a CAPTCHA.
const __CRAWL_ONE_PAGE = ['navigation_failed', 'evaluation_failed'];
const __crawlPages = async (tab, call, act, given) => {
  const options = __crawlOptions(tab, given);
  const state = __crawlState(options);
  const before = state.pages.length;
  let stopped;
  let open = options.from === undefined && options.starts.length === 0;
  if (open) {
    const { url } = await __crawlLook(call, { ...options, waitMs: 0 });
    state.hosts.push(__crawlUrl(url).host);
    state.add(url, 0);
  }
  while (stopped === undefined && state.queue.length > 0) {
    if (state.pages.length - before >= options.maxPages) stopped = 'max_pages';
    else if (__callsRunOut()) stopped = 'max_calls';
    else if (__goatBudgetState()[4] < options.waitMs + 3000) stopped = 'time';
    if (stopped !== undefined) break;
    const [next] = state.queue;
    try {
      if (!open) await act('goto', 'navigate_tab', { url: next.url }, false, true);
      open = false;
      stopped = await __crawlPage(call, state, options, next);
    } catch (error) {
      if (!(error instanceof ScreenError) || error.code === 'invalid_argument') throw error;
      const ofPage = __CRAWL_ONE_PAGE.includes(error.code);
      if (!ofPage && state.pages.length === 0) throw error;
      if (!ofPage) stopped = error.code;
      // After this one the cell sends no more, and the next call would meet the same page again.
      if (ofPage || stopped === 'unknown_outcome') {
        state.skip(next.url, error.code);
        state.queue.shift();
        continue;
      }
    }
    // The page that ended the crawl stays first, for the next call.
    if (stopped === undefined) state.queue.shift();
  }
  const { pages, queue, skipped, hosts } = state;
  return { pages, stopped: stopped ?? 'done', queue, skipped, hosts };
};
