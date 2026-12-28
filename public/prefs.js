// Theme and language, applied before the page is drawn. The server puts `const VI`
// (public/vi.json: English text -> Vietnamese) in front of this file.
(() => {
  const defaults = { lang: 'vi', theme: 'system', refresh: '5' };
  // Taken now: the demo later swaps window.localStorage for one in memory.
  let storage;
  try {
    storage = window.localStorage;
  } catch {
    // Blocked by the browser: the defaults are used.
  }
  const prefs = {
    get(key) {
      try {
        return storage.getItem(`mypay:${key}`) ?? defaults[key];
      } catch {
        return defaults[key];
      }
    },
    set(key, value) {
      try {
        storage.setItem(`mypay:${key}`, value);
      } catch {
        // Not kept, but the page still works.
      }
    },
  };

  const root = document.documentElement;
  const dark = matchMedia('(prefers-color-scheme: dark)');
  function applyTheme() {
    const theme = prefs.get('theme');
    root.dataset.theme =
      theme === 'system' ? (dark.matches ? 'dark' : 'light') : theme;
  }
  applyTheme();
  dark.addEventListener('change', applyTheme);

  const vietnamese = prefs.get('lang') !== 'en';
  root.lang = vietnamese ? 'vi' : 'en';
  root.classList.toggle('translating', vietnamese);

  const has = (text) => vietnamese && Object.hasOwn(VI, text);
  function fill(text, values) {
    let index = 0;
    return text.replace(/\{\}/g, () => values[index++]);
  }
  /** Translates a text of the dashboard; each {} takes the next value. */
  const t = (text, ...values) => fill(has(text) ? VI[text] : text, values);

  // Longest first, so that a specific message wins over a general one.
  const patterns = Object.keys(VI)
    .filter((text) => text.includes('{}'))
    .sort((a, b) => b.length - a.length)
    .map((text) => [
      new RegExp(
        `^${text
          .split('{}')
          .map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
          .join('(.+?)')}$`,
        's',
      ),
      VI[text],
    ]);
  /** Translates a message of the server, where the values are already filled in. */
  function translateMessage(message) {
    if (!vietnamese || !message) return message;
    if (has(message)) return VI[message];
    for (const [pattern, translation] of patterns) {
      const match = pattern.exec(message);
      if (match) return fill(translation, match.slice(1).map(translateMessage));
    }
    return message;
  }

  /** fetch(), with an error that says more than "Failed to fetch". */
  const request = (path, options) =>
    // With this header Cloudflare Access answers 401 instead of leading to its login page.
    fetch(path, {
      ...options,
      headers: { ...options?.headers, 'X-Requested-With': 'XMLHttpRequest' },
    }).catch(() => {
      throw Object.assign(
        new Error(t('Mypay does not answer. Check that it is running and that you are online.')),
        { offline: true },
      );
    });

  /** Translates the texts written in the HTML file. */
  function translatePage() {
    if (!root.classList.contains('translating')) return;
    const translated = (text) => {
      const key = text.trim().replace(/\s+/g, ' ');
      return has(key) ? text.replace(text.trim(), () => VI[key]) : text;
    };
    document.title = translated(document.title);
    const walker = document.createTreeWalker(
      document.body,
      NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT,
    );
    while (walker.nextNode()) {
      const node = walker.currentNode;
      if (node.nodeType === Node.TEXT_NODE) {
        const text = translated(node.data);
        if (text !== node.data) node.data = text;
        continue;
      }
      for (const name of ['placeholder', 'title', 'aria-label', 'alt']) {
        const value = node.getAttribute(name);
        if (value) node.setAttribute(name, translated(value));
      }
    }
    root.classList.remove('translating');
  }
  // Pages call it first thing; this is for a page whose own script did not load.
  document.addEventListener('DOMContentLoaded', translatePage);

  Object.assign(window, {
    prefs,
    applyTheme,
    t,
    translateMessage,
    translatePage,
    request,
    numberLocale: vietnamese ? 'vi-VN' : 'en-US',
    dateLocale: vietnamese ? 'vi-VN' : 'en-GB',
  });
})();
