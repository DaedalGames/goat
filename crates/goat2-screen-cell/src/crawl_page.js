// What tab.crawl() needs of a page besides its text, read-only: address, title and links.
(function (spec) {
  // A link is followed by loading it, and a site can act on that. Whole words only: "Delete a branch" is a page to read.
  const acts = /^((log|sign)[ _-]?(out|off)|delete|remove|destroy|unsubscribe|revoke|deactivate|impersonate|vote|approve|reject|checkout|buy([ _-]?now)?|(add|cart)[ _-]?(to[ _-]?)?(cart|basket|bag|wishlist|add)|로그아웃|삭제|탈퇴)$/i;
  const isAction = (link, to) => {
    const parts = to.pathname.split('/').map((part) => part.replace(/\.\w+$/, ''));
    const pairs = parts.map((part, at) => part + ' ' + parts[at + 1]);
    return [...parts, ...pairs, ...Array.from(to.searchParams).flat(), link.innerText.trim(), link.getAttribute('aria-label') ?? ''].some((part) => acts.test(part));
  };
  const files = /\.(7z|apk|avi|bin|csv|deb|dmg|docx?|epub|exe|gif|gz|ico|iso|jpe?g|json|mov|mp[34]|msi|ods|odt|pdf|pkg|png|pptx?|rar|rpm|rss|svg|tar|tgz|wav|webm|webp|woff2?|xlsx?|xml|zip)$/i;
  const read = () => {
    const links = new Map();
    for (const el of document.querySelectorAll(spec.links)) {
      const link = el.closest('a[href]') ?? el.querySelector('a[href]');
      if (!link || typeof link.href !== 'string' || !/^https?:$/.test(link.protocol) || link.username || link.password) continue;
      const to = new URL(link.href);
      to.hash = '';
      for (const name of Array.from(to.searchParams.keys())) if (/^(utm_.*|fbclid|gclid)$/.test(name)) to.searchParams.delete(name);
      if (links.has(to.href) || to.href.length > 1000) continue;
      const kind = isAction(link, to) ? 'looks_like_action'
        : files.test(to.pathname) || link.hasAttribute('download') ? 'file' : '';
      links.set(to.href, kind);
      if (links.size >= spec.maxLinks) break;
    }
    return Array.from(links);
  };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  return (async () => {
    try { document.querySelector(spec.links); } catch (_) { return ['invalid_selector']; }
    // A page can draw its content after it has loaded. It is read when nothing was added for a while.
    const end = performance.now() + spec.waitMs;
    for (let was = '', still = 0; still < 4 && performance.now() < end;) {
      const now = [document.readyState, document.links.length, document.body?.textContent.length].join(' ');
      still = now === was && document.readyState !== 'loading' ? still + 1 : 0;
      was = now;
      await pause(100);
    }
    return ['ok', document.URL, document.title.slice(0, 300), read()];
  })();
})
