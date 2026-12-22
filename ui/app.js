// Ferro browser chrome: tab strip, address bar, favourites bar and panels.
'use strict';

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

const S = {
  tabs: [], active: null, favorites: [], settings: null, indexed: 0,
  overlay: null, editing: false,
  items: [], sel: -1, suggestSeq: 0, searchSeq: 0,
  dialogs: [], dialog: null,
  settingsTab: 'favorites', favDraft: [], logins: [], editingLogin: null,
  split: null, clipTab: 'clips', clips: [], words: [], wordsDraft: null, devices: [], ls: null,
  clipFilter: '', sendTo: null, dataFolder: null, hotspot: null, hotspotBusy: false, received: [],
  dta: { tab: 'pick', page: null, links: [], checked: new Set(), groups: new Set(['docs', 'sheets', 'archives']), fast: '', sameSite: false, showAll: false, scan: null, jobs: [], folder: '', sub: '', loading: false },
  scrap: { tab: 'library', items: [], open: new Set(), edit: null, query: '', results: null, busy: null, opts: { folder: '', selection: false, depth: 0, sameSite: true, maxPages: 30, title: '' } },
  ai: { tab: 'write', status: null, source: '', sourceKind: '', editable: false, out: '', busy: false, id: 0, lastMode: '', instr: '', chat: [], chatInput: '' },
};

const $ = (q, root = document) => root.querySelector(q);

const PROPS = ['value', 'checked', 'disabled', 'hidden', 'title', 'type', 'placeholder', 'selected'];
function h(tag, attrs, ...kids) {
  const e = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'class') e.className = v;
      else if (k === 'text') e.textContent = v;
      else if (k === 'html') e.innerHTML = v; // only our SVG icons and Rust-escaped snippets
      else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
      else if (PROPS.includes(k)) e[k] = v;
      else e.setAttribute(k, v === true ? '' : v);
    }
  }
  for (const c of kids.flat(Infinity)) {
    if (c === null || c === undefined || c === false) continue;
    e.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return e;
}

const ICONS = {
  back: '<path d="M15 18l-6-6 6-6"/>',
  fwd: '<path d="M9 18l6-6-6-6"/>',
  reload: '<path d="M20 12a8 8 0 1 1-2.34-5.66"/><path d="M20 4v5h-5"/>',
  stop: '<path d="M6 6l12 12M18 6L6 18"/>',
  home: '<path d="M3 11l9-8 9 8"/><path d="M5 10v10h5v-6h4v6h5V10"/>',
  star: '<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3 6.4 20.2l1.1-6.2L3 9.6l6.2-.9z"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="M21 21l-4.3-4.3"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M4.2 4.2l2.1 2.1M17.7 17.7l2.1 2.1M2 12h3M19 12h3M4.2 19.8l2.1-2.1M17.7 6.3l2.1-2.1"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  close: '<path d="M6 6l12 12M18 6L6 18"/>',
  globe: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  app: '<rect x="4" y="4" width="16" height="16" rx="3"/><path d="M8 9l3 3-3 3M13 15h3"/>',
  file: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>',
  lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  history: '<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l3 3"/>',
  bolt: '<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>',
  link: '<path d="M10 14a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-1 1"/><path d="M14 10a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l1-1"/>',
  arrow: '<path d="M5 12h14M13 6l6 6-6 6"/>',
  split: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/>',
  clip: '<rect x="6" y="4" width="12" height="17" rx="2"/><path d="M9 4V3h6v1M9 10h6M9 14h6"/>',
  swap: '<path d="M7 7h13l-4-4M17 17H4l4 4"/>',
  phone: '<rect x="7" y="2" width="10" height="20" rx="2"/><path d="M11 18h2"/>',
  download: '<path d="M12 3v12M7 10l5 5 5-5"/><path d="M4 17v3h16v-3"/>',
  book: '<path d="M4 4h6a3 3 0 0 1 3 3v13a2 2 0 0 0-2-2H4z"/><path d="M20 4h-5a2 2 0 0 0-2 2"/><path d="M20 4v14h-5"/>',
  sparkle: '<path d="M12 3l1.8 4.7L18.5 9.5l-4.7 1.8L12 16l-1.8-4.7L5.5 9.5l4.7-1.8z"/><path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z"/>',
};
function icon(name) {
  return h('span', {
    class: 'ic',
    html: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${ICONS[name] || ICONS.globe}</svg>`,
  });
}

// ------------------------------------------------------------------ helpers

const isInternal = (u) => !u || /^https?:\/\/tauri\.localhost\//.test(u) || u.startsWith('tauri://');
const isDoc = (u) => /rbdoc/.test(u || '');
const shownUrl = (u) => (!u || isInternal(u) || isDoc(u)) ? '' : u;
const activeTab = () => S.tabs.find((t) => t.id === S.active);
const isBookmarklet = (t) => /^\s*javascript:/i.test(t || '');
const kindIcon = (k) => (k === 'folder' ? 'folder' : k === 'program' ? 'app' : k === 'file' ? 'file' : 'globe');

function tabTitle(t) {
  if (t.title && t.title !== 'Loading…') return t.title;
  if (isDoc(t.url)) return 'Document';
  return shownUrl(t.url) || (t.loading && t.url ? 'Loading…' : 'New tab');
}

let toastTimer = null;
function toast(msg, path) {
  const t = $('#toast');
  t.replaceChildren(
    h('span', { text: msg, title: msg }),
    path ? h('button', { text: 'Open', onclick: () => invoke('open_path', { path }).catch((e) => toast(String(e))) }) : null,
    path ? h('button', { text: 'Show in folder', onclick: () => invoke('reveal_path', { path }) }) : null,
  );
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, path ? 10000 : 5000);
}
const fail = (e) => toast(String(e));

/// A toast with its own buttons: actions = [[label, fn], ...]
function toastActions(msg, actions, ms) {
  const t = $('#toast');
  t.replaceChildren(h('span', { text: msg, title: msg }),
    ...actions.map(([label, fn]) => h('button', { text: label, onclick: () => { t.hidden = true; fn(); } })));
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, ms || 12000);
}

// ------------------------------------------------------------------ tabs & toolbar

function renderTabs() {
  $('#tabs').replaceChildren(...S.tabs.map((t) => {
    const fav = t.loading
      ? h('span', { class: 'spinner' })
      : t.favicon
        ? h('img', { class: 'favicon', src: t.favicon, alt: '', onerror: (e) => e.target.replaceWith(icon('globe')) })
        : icon(isDoc(t.url) ? 'file' : isInternal(t.url) ? 'bolt' : 'globe');
    return h('div', {
      class: 'tab' + (t.id === S.active ? ' active' : ''),
      role: 'tab',
      title: tabTitle(t) + (shownUrl(t.url) ? '\n' + t.url : ''),
      onmousedown: (e) => { if (e.button === 1) { e.preventDefault(); invoke('close_tab', { id: t.id }); } },
      onclick: () => { closeOverlay(); invoke('activate_tab', { id: t.id }); },
    },
    fav,
    h('span', { class: 'tab-title', text: tabTitle(t) }),
    h('button', {
      class: 'tab-close', title: 'Close tab (Ctrl+W)',
      onclick: (e) => { e.stopPropagation(); invoke('close_tab', { id: t.id }); },
    }, icon('close')));
  }));
  updateToolbar();
  renderSplit();
}

// ------------------------------------------------------------------ split view

function favIcon(t) {
  return t.loading
    ? h('span', { class: 'spinner' })
    : t.favicon
      ? h('img', { class: 'favicon', src: t.favicon, alt: '', onerror: (e) => e.target.replaceWith(icon('globe')) })
      : icon(isDoc(t.url) ? 'file' : isInternal(t.url) ? 'bolt' : 'globe');
}

function renderSplit() {
  const bar = $('#splitbar');
  const on = !!S.split;
  document.body.classList.toggle('split', on);
  bar.hidden = !on;
  if (!on) { bar.replaceChildren(); return; }
  const pane = (id, right) => {
    const t = S.tabs.find((x) => x.id === id);
    if (!t) return h('div', { class: 'pane' });
    const nav = (action) => (e) => { e.stopPropagation(); invoke('nav_action', { action, tabId: id }).catch(fail); };
    return h('div', {
      class: 'pane' + (id === S.active ? ' on' : ''),
      title: tabTitle(t) + (liveUrl(t) ? '\n' + liveUrl(t) : ''),
      onclick: () => { if (id !== S.active) invoke('activate_tab', { id }); },
    },
    h('button', { class: 'icon', title: 'Back', onclick: nav('back') }, icon('back')),
    h('button', { class: 'icon', title: 'Forward', onclick: nav('forward') }, icon('fwd')),
    h('button', { class: 'icon', title: t.loading ? 'Stop' : 'Reload', onclick: nav(t.loading ? 'stop' : 'reload') }, icon(t.loading ? 'stop' : 'reload')),
    favIcon(t),
    h('span', { class: 'pane-title', text: tabTitle(t) }),
    t.snapshotOf ? h('span', { class: 'saved', text: '⚡ saved' }) : null,
    h('span', { class: 'pane-url', text: shownUrl(liveUrl(t)) }),
    right ? h('button', { class: 'icon', title: 'Swap sides', onclick: (e) => { e.stopPropagation(); invoke('split_swap'); } }, icon('swap')) : null,
    right ? h('button', { class: 'icon', title: 'Close split view (both tabs stay open) — Ctrl+\\', onclick: (e) => { e.stopPropagation(); invoke('split_toggle'); } }, icon('close')) : null);
  };
  bar.replaceChildren(pane(S.split[0], false), h('div', { class: 'pane-gap' }), pane(S.split[1], true));
}

const liveUrl = (t) => (t && (t.snapshotOf || t.url)) || '';

function savedAge(ts) {
  const mins = Math.max(0, Math.round((Date.now() / 1000 - ts) / 60));
  return mins < 1 ? 'just now' : mins < 120 ? `${mins} min ago` : `${Math.round(mins / 60)} h ago`;
}

function updateToolbar() {
  const t = activeTab();
  $('#btn-split').classList.toggle('on', !!S.split);
  $('#btn-split').title = S.split ? 'Close split view (Ctrl+\\)' : 'Split view: open this page again side by side (Ctrl+\\)';
  if (!S.editing) $('#address').value = t ? (t.snapshotOf || shownUrl(t.url)) : '';
  const loading = !!(t && t.loading);
  const rb = $('#btn-reload');
  rb.replaceChildren(icon(loading ? 'stop' : 'reload'));
  rb.title = loading ? 'Stop' : 'Reload (F5)';
  const u = liveUrl(t);
  $('#secure').replaceChildren(
    t && t.snapshotOf ? h('span', { class: 'saved', title: 'Saved copy, shown instantly. The live page replaces it when it has loaded. F5 = live page now.', text: `⚡ saved ${savedAge(t.snapshotSaved)}` })
      : u.startsWith('https://') ? icon('lock')
      : isDoc(u) ? icon('file')
        : u.startsWith('http://') && !isInternal(u) ? h('span', { class: 'plain', text: 'http' })
          : icon('search'));
  $('#btn-star').classList.toggle('on', !!(t && S.favorites.some((f) => f.target === liveUrl(t))));
}

function renderFavs() {
  const box = $('#favs');
  box.replaceChildren(...S.favorites.map((f, i) => h('button', {
    class: 'fav',
    title: `${f.name}\n${isBookmarklet(f.target) ? 'Bookmarklet: runs on the page you are looking at' : f.target}${i < 9 ? `\nAlt+${i + 1}` : ''}${f.keyword ? `\nKeyword: ${f.keyword}` : ''}${f.warm ? '\nKept pre-loaded for instant opening' : ''}`,
    onclick: (e) => openFav(f.id, e.ctrlKey || e.shiftKey),
    onauxclick: (e) => { if (e.button === 1) openFav(f.id, true); },
    oncontextmenu: (e) => { e.preventDefault(); openSettings('favorites'); },
  },
  i < 9 ? h('span', { class: 'fav-n', text: String(i + 1) }) : null,
  icon(isBookmarklet(f.target) ? 'bolt' : kindIcon(f.kind)),
  h('span', { class: 'fav-name', text: f.name }),
  f.warm ? h('span', { class: 'warm', text: '⚡' }) : null)));
  if (!S.favorites.length) {
    box.append(h('span', { class: 'hint', text: 'Ctrl+D or ☆ adds the current page. Folders and programs: ⚙ → Favourites. Alt+1…9 opens them.' }));
  }
  updateToolbar();
}

async function openFav(id, newTab) {
  await closeOverlay();
  invoke('open_favorite', { id, newTab: !!newTab }).catch(fail);
}

async function addFavorite() {
  try {
    const f = await invoke('add_current_favorite');
    setTimeout(() => {
      const i = S.favorites.findIndex((x) => x.id === f.id);
      toast(`★ Added “${f.name}”${i >= 0 && i < 9 ? ` — open it with Alt+${i + 1}` : ''}`);
    }, 50);
  } catch (e) { fail(e); }
}

// ------------------------------------------------------------------ overlay

async function openOverlay(name) {
  document.querySelectorAll('#overlay .panel').forEach((p) => { p.hidden = p.dataset.panel !== name; });
  $('#overlay').hidden = false;
  const was = S.overlay;
  S.overlay = name;
  if (!was) await invoke('set_overlay', { open: true }).catch(() => {});
}

async function closeOverlay(focusPage) {
  if (!S.overlay) return;
  S.overlay = null;
  $('#overlay').hidden = true;
  document.querySelectorAll('#overlay .panel').forEach((p) => { p.hidden = true; });
  await invoke('set_overlay', { open: false }).catch(() => {});
  if (focusPage) invoke('focus_content').catch(() => {});
  if (S.dialogs.length && !S.dialog) setTimeout(nextDialog, 30);
}

// ------------------------------------------------------------------ address bar + suggestions

const address = () => $('#address');

function focusAddress() {
  const a = address();
  a.focus();
  a.select();
}

let suggestTimer = null;
function onAddressInput() {
  S.editing = true;
  const q = address().value.trim();
  if (!q) { if (S.overlay === 'suggest') closeOverlay(); return; }
  if (S.overlay !== 'suggest') openOverlay('suggest');
  clearTimeout(suggestTimer);
  suggestTimer = setTimeout(() => runSuggest(q), 50);
}

async function runSuggest(q) {
  const seq = ++S.suggestSeq;
  let res;
  try { res = await invoke('suggest', { query: q }); } catch (e) { res = { favorites: [], history: [], index: [] }; }
  if (seq !== S.suggestSeq || S.overlay !== 'suggest') return;
  const items = [{ kind: 'go', group: '', title: q, sub: 'Open address, path or keyword — or search', icon: 'arrow', input: q }];
  for (const f of res.favorites) {
    items.push({ kind: 'fav', group: 'Favourites', id: f.id, title: f.name, sub: f.target, icon: kindIcon(f.kind), badge: f.keyword ? `keyword: ${f.keyword}` : null });
  }
  const seen = new Set();
  for (const x of res.history) {
    seen.add(x.url);
    items.push({ kind: 'url', group: 'History', url: x.url, title: x.title || x.url, sub: x.url, icon: 'history', badge: `${x.visits}×` });
  }
  for (const x of res.index) {
    if (seen.has(x.url)) continue;
    items.push({
      kind: 'url', group: 'Found in your pages', url: x.url, title: x.title || x.url, sub: x.url,
      icon: x.depth ? 'link' : 'file', snippet: x.snippet, badge: x.depth ? 'linked page' : null,
    });
  }
  items.push({ kind: 'web', group: 'Web', title: `Search the web for “${q}”`, icon: 'search', input: `? ${q}` });
  S.items = items;
  S.sel = 0;
  renderSuggest();
}

function renderSuggest() {
  const box = $('#suggest-list');
  const out = [];
  let group = null;
  S.items.forEach((it, i) => {
    if (it.group && it.group !== group) { group = it.group; out.push(h('div', { class: 'sg-head', text: group })); }
    out.push(h('div', {
      class: 'sg' + (i === S.sel ? ' sel' : ''),
      onmousedown: (e) => e.preventDefault(), // keep focus in the address bar
      onclick: (e) => activateItem(it, e.ctrlKey || e.shiftKey),
      onmouseenter: () => { S.sel = i; highlight(); },
    },
    icon(it.icon || 'globe'),
    h('div', { class: 'sg-title', text: it.title }),
    it.badge ? h('span', { class: 'sg-badge', text: it.badge }) : null,
    it.sub ? h('div', { class: 'sg-sub', text: it.sub }) : null,
    it.snippet ? h('div', { class: 'sg-snip', html: it.snippet }) : null));
  });
  box.replaceChildren(...out);
}

function highlight() {
  document.querySelectorAll('#suggest-list .sg').forEach((el, i) => el.classList.toggle('sel', i === S.sel));
  const sel = document.querySelectorAll('#suggest-list .sg')[S.sel];
  if (sel) sel.scrollIntoView({ block: 'nearest' });
}

async function activateItem(it, newTab) {
  S.editing = false;
  address().blur();
  await closeOverlay();
  if (it.kind === 'fav') return openFav(it.id, newTab);
  const input = it.kind === 'url' ? it.url : it.input;
  invoke('navigate_input', { input, newTab: !!newTab }).catch(fail);
  updateToolbar();
}

function wireAddressBar() {
  const a = address();
  a.addEventListener('focus', () => { S.editing = true; setTimeout(() => a.select(), 0); });
  a.addEventListener('blur', () => {
    setTimeout(() => {
      if (document.activeElement !== a && S.overlay !== 'suggest') { S.editing = false; updateToolbar(); }
    }, 120);
  });
  a.addEventListener('input', onAddressInput);
  a.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' && S.overlay === 'suggest') {
      e.preventDefault(); S.sel = Math.min(S.items.length - 1, S.sel + 1); highlight();
    } else if (e.key === 'ArrowUp' && S.overlay === 'suggest') {
      e.preventDefault(); S.sel = Math.max(0, S.sel - 1); highlight();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const newTab = e.altKey || (e.ctrlKey && e.shiftKey);
      const it = S.overlay === 'suggest' && S.items[S.sel];
      const value = a.value.trim();
      if (it && !(it.kind === 'go' && it.input !== value)) activateItem(it, newTab);
      else if (value) activateItem({ kind: 'go', input: value }, newTab);
    } else if (e.key === 'Escape') {
      e.preventDefault(); e.stopPropagation();
      S.editing = false;
      closeOverlay(true);
      updateToolbar();
    }
  });
}

// ------------------------------------------------------------------ index & search panel
// "This tab" = the page in the current tab + the pages it links to (one level down).

S.scope = 'tab';
S.tabInfo = null;
S.crawlStarted = false;
let tabPoll = null;

async function openSearch(q, scope) {
  await openOverlay('search');
  S.tabInfo = await invoke('tab_index_info').catch(() => null);
  S.scope = scope || (S.tabInfo ? 'tab' : 'all');
  if (!S.tabInfo) S.scope = 'all';
  S.crawlStarted = false;
  const inp = $('#search-input');
  if (q) inp.value = q;
  inp.focus();
  inp.select();
  renderScope();
  clearInterval(tabPoll);
  tabPoll = setInterval(async () => {
    if (S.overlay !== 'search') { clearInterval(tabPoll); return; }
    if (S.scope !== 'tab') return;
    const before = S.tabInfo && S.tabInfo.linkedIndexed;
    S.tabInfo = await invoke('tab_index_info').catch(() => S.tabInfo);
    renderTabIndex();
    if (S.tabInfo && S.tabInfo.linkedIndexed !== before && $('#search-input').value.trim()) runSearch();
  }, 2500);
}

function renderScope() {
  document.querySelectorAll('#scope-seg button').forEach((b) => b.classList.toggle('on', b.dataset.scope === S.scope));
  $('#search-input').placeholder = S.scope === 'tab'
    ? 'Search words in this page and the pages it links to'
    : 'Search every page you have opened and indexed';
  renderTabIndex();
  runSearch();
}

async function renderTabIndex() {
  const box = $('#tab-index');
  if (S.scope === 'all') {
    const s = await invoke('index_stats').catch(() => ({ pages: 0 }));
    if (S.scope !== 'all') return;
    box.replaceChildren(h('div', { class: 'ti-stats' }, h('b', { text: s.pages.toLocaleString() }),
      ' pages in your local index: every page you opened, plus the linked pages you indexed.'));
    return;
  }
  const info = S.tabInfo;
  if (!info) { box.replaceChildren(h('span', { class: 'muted', text: 'This tab is not showing a web page.' })); return; }
  const per = (S.settings && S.settings.crawlMaxLinks) || 100;
  box.replaceChildren(
    h('div', { class: 'ti-title', text: info.title || info.url }),
    h('div', { class: 'ti-url', text: info.url }),
    h('div', { class: 'ti-stats' },
      info.pageIndexed ? '✓ This page is indexed' : '… this page is being indexed',
      ' · ', h('b', { text: info.linkedIndexed.toLocaleString() }), ' linked pages indexed'),
    h('div', { class: 'toolbar-row' },
      h('button', {
        class: 'btn primary',
        text: S.crawlStarted ? 'Index the next batch' : 'Index linked pages (one level down)',
        onclick: crawlTab,
      }),
      h('span', { class: 'muted', text: `Up to ${per} links per press, fetched one at a time with your login. Stops by itself if the server gets slow.` })));
}

async function crawlTab() {
  try {
    await invoke('crawl_tab');
    S.crawlStarted = true;
    toast('Indexing linked pages in the background. You can keep working.');
    renderTabIndex();
  } catch (e) { fail(e); }
}

function firstMark(html) {
  const d = document.createElement('div');
  d.innerHTML = html || '';
  const m = d.querySelector('mark');
  return m ? m.textContent : '';
}

let searchTimer = null;
async function runSearch() {
  const q = $('#search-input').value.trim();
  const list = $('#search-results');
  if (!q) {
    list.replaceChildren(h('p', { class: 'muted', text: S.scope === 'tab'
      ? 'Type words to find them in this page and in every linked page indexed above (including linked PDF, Word and Excel files).'
      : 'Type words to search all your indexed pages.' }));
    return;
  }
  const seq = ++S.searchSeq;
  let hits = [];
  try { hits = await invoke('search_index', { query: q, limit: 100, scope: S.scope }); } catch (e) { hits = []; }
  if (seq !== S.searchSeq) return;
  const tabUrl = S.tabInfo && S.tabInfo.url;
  list.replaceChildren(...(hits.length ? hits.map((x) => {
    const here = x.url === tabUrl;
    return h('a', {
      class: 'hit', href: '#',
      onclick: async (e) => {
        e.preventDefault();
        const newTab = e.ctrlKey || e.shiftKey;
        await closeOverlay();
        if (here && !newTab) invoke('find_in_page', { text: firstMark(x.snippet) || q.split(/\s+/)[0] }).catch(fail);
        else invoke('navigate_input', { input: x.url, newTab }).catch(fail);
      },
    },
    h('div', { class: 'hit-title' }, x.title || x.url,
      here ? h('span', { class: 'hit-badge', text: 'in this page: click to jump there' })
        : x.depth ? h('span', { class: 'hit-badge', text: 'linked page' }) : null),
    h('div', { class: 'hit-url', text: x.url }),
    h('div', { class: 'hit-snippet', html: x.snippet }),
    x.depth && x.parent !== tabUrl ? h('div', { class: 'hit-parent', text: `Linked from ${x.parent}` }) : null);
  }) : [h('p', { class: 'muted', text: S.scope === 'tab' && S.tabInfo && !S.tabInfo.linkedIndexed
    ? 'No matches in this page. Press “Index linked pages” to also search the pages it links to.'
    : 'No matches.' })]));
}

// 🔍 / Ctrl+K: the page decides (VMA Search bar on list pages), Shift = Ferro's own index
function pageSearch(ferroOnly) {
  if (ferroOnly) { openSearch(); return; }
  closeOverlay();
  invoke('page_search').catch(() => openSearch());
}

// ------------------------------------------------------------------ clipboard, shortcut words, phone

async function openClip(tab) {
  if (tab) S.clipTab = tab;
  await openOverlay('clip');
  const [clips, words, ls] = await Promise.all([
    invoke('list_clips').catch(() => S.clips),
    invoke('get_shortcut_list').catch(() => S.words),
    invoke('localsend_info').catch(() => null),
  ]);
  S.clips = clips; S.words = words; S.ls = ls; if (ls) S.devices = ls.devices;
  S.wordsDraft = null;
  renderClip();
}

function renderClip() {
  document.querySelectorAll('#clip-nav button').forEach((b) => b.classList.toggle('on', b.dataset.tab === S.clipTab));
  const body = h('div');
  $('#clip-body').replaceChildren(body);
  ({ clips: renderClips, words: renderWords, phone: renderPhone })[S.clipTab](body);
}

function srcLabel(src) {
  if (/^localsend/i.test(src || '')) return '📱 ' + (src.split(':').slice(1).join(':').trim() || 'from phone');
  return { page: 'copied in Ferro', phone: '📱 from phone', clipboard: 'Windows clipboard', manual: 'added' }[src] || src || '';
}

function ago(at) {
  const s = Math.max(0, Date.now() / 1000 - at);
  return s < 60 ? 'just now' : s < 3600 ? `${Math.round(s / 60)} min ago` : s < 86400 ? `${Math.round(s / 3600)} h ago` : new Date(at * 1000).toLocaleDateString();
}

const useText = (text, mode) => invoke('use_text', { text, mode })
  .then(() => { if (mode === 'insert') closeOverlay(); toast(mode === 'insert' ? 'Pasted' : 'Copied — Ctrl+V to paste'); })
  .catch(fail);

async function sendToPhone(text) {
  const devs = S.devices || [];
  if (!devs.length) { toast('No phone found. Open LocalSend on the phone (same network).'); openClip('phone'); return; }
  const fp = (devs.find((d) => d.fingerprint === S.sendTo) || devs[0]).fingerprint;
  const d = devs.find((x) => x.fingerprint === fp);
  toast(`Sending to ${d.alias}…`);
  try { toast(await invoke('localsend_send', { fingerprint: fp, text })); } catch (e) { fail(e); }
}

async function runBookmarklet(code) {
  await closeOverlay();
  invoke('run_bookmarklet', { code }).catch(fail);
}

async function saveBookmarklet(code) {
  const name = /vma[_-]?ds|vma search/i.test(code) ? 'VMA Search' : 'Bookmarklet';
  const list = [...S.favorites, { id: '', name, target: code.trim(), kind: 'url', keyword: '', args: '', warm: false }];
  try {
    S.favorites = await invoke('save_favorites', { favorites: list });
    renderFavs();
    toastActions(`★ “${name}” is on the favourites bar — click it on any page to run it.`, [
      ['Rename', () => openSettings('favorites')],
    ], 10000);
  } catch (e) { fail(e); }
}

function renderClips(body) {
  const search = h('input', {
    class: 'big-input', placeholder: 'Search copied text', value: S.clipFilter, spellcheck: 'false',
    oninput: (e) => { S.clipFilter = e.target.value; draw(); },
  });
  const list = h('div');
  const draw = () => {
    const q = S.clipFilter.trim().toLowerCase();
    const items = S.clips.filter((c) => !q || c.text.toLowerCase().includes(q));
    list.replaceChildren(...(items.length ? items.map((c) => {
      const txt = h('div', { class: 'clip-text', text: c.text, title: 'Click to copy. Double-click to show all.', onclick: () => useText(c.text, 'copy'), ondblclick: (e) => e.currentTarget.classList.toggle('open') });
      return h('div', { class: 'clip' + (c.pinned ? ' pinned' : '') },
        h('div', { style: 'flex:1;min-width:0' }, txt,
          h('div', { class: 'clip-meta', text: `${c.pinned ? '📌 pinned · ' : ''}${srcLabel(c.source)} · ${ago(c.at)} · ${c.text.length} chars` })),
        h('div', { class: 'clip-actions' },
          isBookmarklet(c.text) ? h('button', { class: 'chip', text: '▶ Run', title: 'Run this bookmarklet on the current page', onclick: () => runBookmarklet(c.text) }) : null,
          isBookmarklet(c.text) ? h('button', { class: 'chip', text: '★ Save', title: 'Save on the favourites bar', onclick: () => saveBookmarklet(c.text) }) : null,
          h('button', { class: 'chip', text: 'Copy', onclick: () => useText(c.text, 'copy') }),
          h('button', { class: 'chip', text: 'Paste into page', title: 'Types it where the cursor is in the page', onclick: () => useText(c.text, 'insert') }),
          h('button', { class: 'chip', text: '📱 Send', title: 'Send to phone (LocalSend)', onclick: () => sendToPhone(c.text) }),
          h('button', { class: 'chip' + (c.pinned ? ' pin-on' : ''), text: c.pinned ? 'Unpin' : '📌 Pin', disabled: !c.id, onclick: async () => { S.clips = await invoke('pin_clip', { id: c.id, pinned: !c.pinned }).catch((e) => { fail(e); return S.clips; }); draw(); } }),
          h('button', { class: 'chip', text: 'Make word', title: 'Save as a shortcut word', onclick: () => { S.wordsDraft = [...S.words.map((w) => ({ ...w })), { key: '', text: c.text }]; S.clipTab = 'words'; renderClip(); } }),
          h('button', { class: 'chip danger', text: '✕', title: 'Delete', disabled: !c.id, onclick: async () => { S.clips = await invoke('delete_clip', { id: c.id }).catch((e) => { fail(e); return S.clips; }); draw(); } })));
    }) : [h('p', { class: 'note', text: q ? 'Nothing matches.' : 'Text you copy in Ferro (Ctrl+C) and text sent from your phone shows here. Pin what you use often — pinned items are never removed.' })]));
  };
  body.append(search,
    h('div', { class: 'toolbar-row' },
      h('button', { class: 'btn', text: 'Add Windows clipboard', title: 'Add whatever is on the clipboard now (e.g. copied in Outlook)', onclick: async () => { try { S.clips = await invoke('add_clip', { text: null }); draw(); } catch (e) { fail(e); } } }),
      h('span', { style: 'flex:1' }),
      h('button', { class: 'btn danger', text: 'Clear unpinned', onclick: async () => { S.clips = await invoke('clear_clips').catch(() => S.clips); draw(); } })),
    list);
  draw();
  setTimeout(() => search.focus(), 30);
}

function renderWords(body) {
  if (!S.wordsDraft) S.wordsDraft = S.words.map((w) => ({ ...w }));
  const d = S.wordsDraft;
  if (!d.length) d.push({ key: '', text: '' });
  const rows = d.map((w, i) => h('tr', null,
    h('td', { class: 'word-key' }, h('input', { type: 'text', value: w.key, placeholder: 'e.g. ackm', spellcheck: 'false', oninput: (e) => { w.key = e.target.value.replace(/\s+/g, ''); } })),
    h('td', null, (() => { const t = h('textarea', { placeholder: 'Full text, e.g. a complete mail', oninput: (e) => { w.text = e.target.value; } }); t.value = w.text; return t; })()),
    h('td', { class: 'row-actions' },
      h('button', { class: 'mini', title: 'Copy text', text: '⧉', onclick: () => useText(w.text, 'copy') }),
      h('button', { class: 'mini', title: 'Remove', text: '✕', onclick: () => { d.splice(i, 1); renderClip(); } }))));
  body.append(
    h('p', { class: 'note', text: 'Type a shortcut word in any text box on an intranet page (VMA mail, forms…) and press Space or Tab — it is replaced by the full text. Words are matched exactly (case ignored if no exact match).' }),
    h('table', { class: 'edit' }, h('tr', null, h('th', { text: 'Word' }), h('th', { text: 'Replaced by' }), h('th')), rows),
    h('div', { class: 'toolbar-row' },
      h('button', { class: 'btn', text: '+ Add word', onclick: () => { d.push({ key: '', text: '' }); renderClip(); } }),
      h('span', { style: 'flex:1' }),
      h('button', { class: 'btn primary', text: 'Save words', onclick: async () => {
        try {
          S.words = await invoke('save_shortcuts', { shortcuts: d.filter((w) => w.key.trim() && w.text) });
          S.wordsDraft = null; renderClip(); toast(`${S.words.length} shortcut word(s) saved`);
        } catch (e) { fail(e); }
      } })));
}

function renderPhone(body) {
  const ls = S.ls || {};
  const devs = S.devices || [];
  if (!S.sendTo && devs.length) S.sendTo = devs[0].fingerprint;
  const box = h('textarea', { id: 'send-text', placeholder: 'Text to send to the phone' });
  const t = activeTab();
  const nets = ls.networks || [];
  const hs = S.hotspot;
  const hsOn = (hs && hs.state === 'on') || nets.some((n) => n.hotspot);
  const wifiNet = nets.find((n) => !n.hotspot);
  const setHotspot = async (action) => {
    S.hotspotBusy = true; renderClip();
    try { S.hotspot = await invoke('hotspot', { action }); } catch (e) { fail(e); }
    S.hotspotBusy = false;
    S.ls = await invoke('localsend_info').catch(() => S.ls);
    renderClip();
    if (S.hotspot && S.hotspot.error) toast('Hotspot: ' + S.hotspot.error);
  };
  if (ls.running && !hs && !S.hotspotBusy) {
    S.hotspotBusy = true;
    invoke('hotspot', { action: 'status' }).then((r) => { S.hotspot = r; }).catch((e) => { S.hotspot = { state: 'unknown', error: String(e) }; }).finally(() => { S.hotspotBusy = false; if (S.overlay === 'clip' && S.clipTab === 'phone') renderClip(); });
  }
  const netCard = h('div', { class: 'card' },
    h('b', { text: ls.wifiOnly ? 'Network (Wi-Fi only — the ship / office LAN is never used)' : 'Network (all adapters)' }),
    h('div', { class: 'muted', text: nets.length
      ? nets.map((n) => `${n.hotspot ? 'PC hotspot' : n.wifi ? 'Wi-Fi' : n.name} ${n.ip}`).join(' · ')
      : 'No Wi-Fi network connected.' }),
    hsOn && hs && hs.ssid ? h('div', { class: 'hotspot' },
      h('div', { class: 'qr', html: hs.qrSvg || '' }),
      h('div', null,
        h('div', { class: 'section-title', style: 'margin-top:0', text: 'PC hotspot is on' }),
        h('div', null, 'Network: ', h('b', { text: hs.ssid })),
        h('div', null, 'Password: ', h('b', { class: 'mono', text: hs.passphrase })),
        h('div', { class: 'muted', text: `${hs.clients || 0} device(s) connected` }),
        h('p', { class: 'note', text: 'iPhone: point the Camera at the code (or Settings → Wi-Fi → this network), then open LocalSend. The iPhone keeps using mobile data for the internet.' }),
        h('p', { class: 'note', text: 'To keep it on all the time: Windows Settings → Network & internet → Mobile hotspot → Power saving: Off. (Ferro also restarts it within ~30 s if Windows switches it off.)' }))) : null,
    h('div', { class: 'toolbar-row' },
      S.hotspotBusy ? h('span', { class: 'muted', text: 'Asking Windows…' })
        : hsOn ? h('button', { class: 'btn', text: 'Stop PC hotspot', onclick: () => setHotspot('stop') })
          : h('button', { class: 'btn' + (wifiNet ? '' : ' primary'), text: 'Start PC hotspot', title: 'Windows Mobile hotspot on this PC, so the phone can join it directly', onclick: () => setHotspot('start') }),
      hs && hs.error ? h('span', { class: 'warn-text', text: hs.error }) : null));
  body.append(
    netCard,
    h('div', { class: 'card' },
      h('div', null, h('span', { class: 'status-dot' + (ls.running ? '' : ' off') }),
        h('b', { text: ls.running ? `Ferro is visible on your phones as “${ls.name}”` : 'LocalSend is off' }),
        ls.running ? h('span', { class: 'muted', text: `  · port ${ls.port}` }) : null),
      h('p', { class: 'note', text: ls.running
        ? 'On the iPhone open LocalSend → Send → Text / Photos, then tap this PC. Text pops up here (copied + kept in Clipboard); photos and files get “Attach to page” and are saved in Downloads\\LocalSend. Not listed on the iPhone? Both must be on the same Wi-Fi or the PC hotspot; allow Ferro in the Windows Firewall prompt; on the iPhone allow LocalSend under Settings → Privacy → Local Network.'
        : 'Switch it on in ⚙ → Settings → Clipboard & phone, then restart Ferro.' })),
    h('div', { class: 'toolbar-row' },
      h('div', { class: 'section-title', style: 'margin:0', text: devs.length ? 'Phones found' : 'No phones found yet' }),
      h('span', { style: 'flex:1' }),
      h('span', { class: 'muted', text: 'Ferro announces itself every 2 s and searches the network every 20 s' }),
      h('button', { class: 'btn', text: S.scanning ? 'Searching…' : 'Search for phones now', disabled: !!S.scanning, onclick: async () => {
        S.scanning = true; renderClip();
        try { S.ls = await invoke('localsend_scan'); S.devices = S.ls.devices; } catch (e) { fail(e); }
        S.scanning = false; renderClip();
      } })),
    ...(devs.length ? devs.map((d) => h('label', { class: 'device' },
      h('input', { type: 'radio', name: 'dev', checked: d.fingerprint === S.sendTo, onchange: () => { S.sendTo = d.fingerprint; } }),
      icon('phone'),
      h('div', { class: 'grow' }, h('b', { text: d.alias }), h('div', { class: 'muted', text: `${d.deviceModel || d.deviceType} · ${d.ip}` })))) :
      [h('p', { class: 'note', text: 'Open the LocalSend app on the phone (it announces itself when it starts).' })]),
    ...(S.received.length ? [h('div', { class: 'section-title', text: 'Received from the phone' })] : []),
    ...S.received.map((f) => h('div', { class: 'clip' },
      h('div', { style: 'flex:1;min-width:0' }, h('div', { class: 'clip-text', text: f.name }),
        h('div', { class: 'clip-meta', text: `📱 ${f.from} · ${ago(f.at)}` })),
      h('div', { class: 'clip-actions' },
        h('button', { class: 'chip', text: '📎 Attach to page', onclick: async () => { await closeOverlay(); invoke('attach_to_page', { paths: [f.path] }).catch(fail); } }),
        h('button', { class: 'chip', text: 'Open', onclick: () => invoke('open_path', { path: f.path }).catch(fail) }),
        h('button', { class: 'chip', text: 'Show in folder', onclick: () => invoke('reveal_path', { path: f.path }) })))),
    h('div', { class: 'section-title', text: 'Send text to the phone' }),
    box,
    h('div', { class: 'toolbar-row' },
      h('button', { class: 'btn', text: 'This page link', disabled: !t || !liveUrl(t), onclick: () => { box.value = liveUrl(t); } }),
      h('button', { class: 'btn', text: 'Latest copied text', disabled: !S.clips.length, onclick: () => { box.value = S.clips[0].text; } }),
      h('span', { style: 'flex:1' }),
      h('button', { class: 'btn primary', text: 'Send', disabled: !devs.length, onclick: () => sendToPhone(box.value) })));
}

// ------------------------------------------------------------------ shared helpers

// append / replace children, skipping null (no stray "null" text)
const put = (el, ...kids) => el.append(...kids.flat(Infinity).filter((k) => k !== null && k !== undefined && k !== false));
const swap = (el, ...kids) => { el.replaceChildren(); put(el, ...kids); };
const hostOf = (u) => { try { return new URL(u).hostname; } catch (e) { return ''; } };
const safeName = (s) => (s || '').replace(/[<>:"/\\|?*\u0000-\u001f]+/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 60);
const fmtBytes = (n) => (n >= 1073741824 ? (n / 1073741824).toFixed(2) + ' GB' : n >= 1048576 ? (n / 1048576).toFixed(1) + ' MB' : n >= 1024 ? Math.round(n / 1024) + ' KB' : (n || 0) + ' B');
function soon(fn) { let t = 0; return () => { if (!t) t = setTimeout(() => { t = 0; fn(); }, 150); }; }
const fileOf = (u) => { try { const p = new URL(u).pathname.split('/').filter(Boolean); return decodeURIComponent(p[p.length - 1] || new URL(u).hostname); } catch (e) { return u; } };
const extOf = (u) => { const f = fileOf(u); const i = f.lastIndexOf('.'); return i > 0 ? f.slice(i + 1).toLowerCase().slice(0, 6) : ''; };

// ------------------------------------------------------------------ Download all (DownThemAll-style)

const DTA_GROUPS = [
  ['docs', 'Documents', ['pdf', 'doc', 'docx', 'odt', 'rtf', 'txt', 'ppt', 'pptx', 'msg', 'eml', 'xml']],
  ['sheets', 'Spreadsheets', ['xls', 'xlsx', 'xlsm', 'csv', 'ods']],
  ['images', 'Pictures', ['jpg', 'jpeg', 'png', 'gif', 'bmp', 'webp', 'tif', 'tiff', 'svg', 'heic']],
  ['archives', 'Archives', ['zip', 'rar', '7z', 'gz', 'tar']],
  ['media', 'Audio / video', ['mp4', 'mp3', 'avi', 'mov', 'wmv', 'wav', 'm4a']],
  ['programs', 'Programs', ['exe', 'msi']],
  ['pages', 'Web pages', ['htm', 'html', 'jsp', 'asp', 'aspx', 'php', '']],
];
const renderDtaSoon = soon(() => renderDta());

function linkGroup(l) {
  const e = extOf(l.url);
  for (const [id, , exts] of DTA_GROUPS) if (exts.includes(e)) return id;
  return l.kind === 'image' ? 'images' : l.kind === 'media' ? 'media' : 'other';
}
function fastMatch(l) {
  const f = S.dta.fast.trim();
  if (!f) return true;
  const hay = (l.url + ' ' + (l.text || '')).toLowerCase();
  if (f.startsWith('/') && f.lastIndexOf('/') > 0) {
    try { return new RegExp(f.slice(1, f.lastIndexOf('/')), f.slice(f.lastIndexOf('/') + 1) || 'i').test(l.url + ' ' + l.text); } catch (e) { return false; }
  }
  return f.split(',').map((x) => x.trim().toLowerCase()).filter(Boolean).some((w) => {
    if (w.includes('*') || w.includes('?')) {
      const re = new RegExp('^' + w.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.') + '$', 'i');
      return re.test(fileOf(l.url)) || re.test(l.url);
    }
    return hay.includes(w);
  });
}
function matchesDta(l) {
  const d = S.dta;
  if (d.sameSite && d.page && hostOf(l.url) !== hostOf(d.page.url)) return false;
  // the fast filter, when used, decides on its own (like DownThemAll)
  if (d.fast.trim()) return fastMatch(l);
  return d.groups.has(linkGroup(l));
}
function applyDtaFilters() {
  const d = S.dta;
  d.checked = new Set(d.links.filter(matchesDta).map((l) => l.url));
}
function updateDtaBadge() {
  const active = S.dta.jobs.filter((j) => j.state === 'running' || j.state === 'queued').length;
  const c = $('#dta-count');
  if (c) c.textContent = S.dta.jobs.length ? `(${active ? active + ' active' : S.dta.jobs.length})` : '';
  $('#btn-dta').classList.toggle('on', active > 0);
}

async function openDta(tab) {
  const d = S.dta;
  d.tab = tab || 'pick';
  await openOverlay('dta');
  if (!d.folder && S.settings) d.folder = S.settings.dtaFolder || '';
  d.jobs = await invoke('dta_list').catch(() => d.jobs);
  updateDtaBadge();
  if (d.tab === 'pick') {
    d.loading = true; d.links = []; d.page = null; d.scan = null;
    renderDta();
    invoke('dta_collect').catch((e) => { d.loading = false; d.err = String(e); renderDta(); });
  } else renderDta();
}

function renderDta() {
  const d = S.dta;
  document.querySelectorAll('#dta-nav button').forEach((b) => b.classList.toggle('on', b.dataset.tab === d.tab));
  const body = h('div');
  $('#dta-body').replaceChildren(body);
  if (d.tab === 'queue') return renderDtaQueue(body);
  if (d.loading) { put(body, h('p', { class: 'note', text: 'Reading the links on this page…' })); return; }
  if (!d.page) { put(body, h('p', { class: 'note', text: d.err || 'Open a web page first, then press ⬇ (Ctrl+Shift+D).' })); d.err = ''; return; }
  const sel = d.links.filter((l) => d.checked.has(l.url)).length;
  const counts = {};
  for (const l of d.links) { const g = linkGroup(l); counts[g] = (counts[g] || 0) + 1; }
  const chip = (id, label) => h('button', {
    class: 'chip' + (d.groups.has(id) ? ' on' : ''), text: `${label} ${counts[id] || 0}`,
    onclick: () => { d.groups.has(id) ? d.groups.delete(id) : d.groups.add(id); applyDtaFilters(); renderDta(); },
  });
  const fast = h('input', {
    class: 'big-input', style: 'height:36px;font-size:14px', placeholder: 'Fast filter: words, *.pdf, *report*  or /regex/   (commas = any of them)', value: d.fast, spellcheck: 'false',
    oninput: (e) => { d.fast = e.target.value; applyDtaFilters(); renderListOnly(); count.textContent = `${d.links.filter((x) => d.checked.has(x.url)).length} selected`; },
  });
  const list = h('div', { class: 'dta-list' });
  const renderListOnly = () => {
    const rows = d.links.filter((l) => d.showAll || matchesDta(l) || d.checked.has(l.url));
    swap(list, ...rows.slice(0, 3000).map((l) => {
      const on = d.checked.has(l.url);
      return h('label', { class: 'dta-row' + (on ? '' : ' off') },
        h('input', { type: 'checkbox', checked: on, onchange: (e) => { e.target.checked ? d.checked.add(l.url) : d.checked.delete(l.url); e.target.closest('.dta-row').classList.toggle('off', !e.target.checked); count.textContent = `${d.links.filter((x) => d.checked.has(x.url)).length} selected`; } }),
        h('div', { class: 'dta-name', title: l.url },
          h('b', { text: fileOf(l.url) + (l.text && l.text !== fileOf(l.url) ? '  —  ' + l.text : '') }),
          h('span', { class: 'muted', text: l.foundOn ? `in ${fileOf(l.foundOn)} · ${l.url}` : l.url })),
        h('span', { class: 'ext', text: extOf(l.url) || l.kind }));
    }), rows.length > 3000 ? h('p', { class: 'note', style: 'padding:8px', text: `…and ${rows.length - 3000} more (narrow the filter to see them)` }) : null);
    if (!rows.length) list.append(h('p', { class: 'note', style: 'padding:10px', text: 'Nothing matches. Tick other types, or “Show all links”.' }));
  };
  const count = h('b', { text: `${sel} selected` });
  const pages = d.links.filter((l) => l.kind === 'link' && linkGroup(l) === 'pages' && (!d.sameSite || hostOf(l.url) === hostOf(d.page.url)) && !l.foundOn);
  const mask = h('input', { value: (S.settings && S.settings.dtaMask) || '*name*.*ext*', spellcheck: 'false', title: '*name* *ext* *text* (link text) *title* (page title) *num* *date* *host* *subdirs* *flatsubdirs* — use \\ for sub-folders' });
  const sub = h('input', { value: d.sub, placeholder: '(none)', oninput: (e) => { d.sub = e.target.value; } });
  const folder = h('input', { value: d.folder, placeholder: 'Downloads folder', oninput: (e) => { d.folder = e.target.value; } });
  const conflict = h('select', null, ...[['rename', 'Add (2), (3)…'], ['skip', 'Skip it'], ['overwrite', 'Overwrite']].map(([v, t]) => h('option', { value: v, text: t, selected: ((S.settings && S.settings.dtaConflict) || 'rename') === v })));
  const conc = h('input', { type: 'number', min: '1', max: '10', value: String((S.settings && S.settings.dtaConcurrency) || 4) });
  put(body, 
    h('div', { class: 'muted', text: `${d.page.title || ''}  ·  ${d.links.length} links found` }),
    h('div', { class: 'chips' }, ...DTA_GROUPS.map(([id, label]) => chip(id, label)), counts.other ? chip('other', 'Other') : null),
    fast,
    h('div', { class: 'toolbar-row', style: 'margin-top:8px' },
      count,
      h('button', { class: 'btn', text: 'All', onclick: () => { rowsNow().forEach((l) => d.checked.add(l.url)); renderDta(); } }),
      h('button', { class: 'btn', text: 'None', onclick: () => { d.checked.clear(); renderDta(); } }),
      h('button', { class: 'btn', text: 'Invert', onclick: () => { rowsNow().forEach((l) => (d.checked.has(l.url) ? d.checked.delete(l.url) : d.checked.add(l.url))); renderDta(); } }),
      h('label', { class: 'muted' }, h('input', { type: 'checkbox', checked: d.sameSite, onchange: (e) => { d.sameSite = e.target.checked; applyDtaFilters(); renderDta(); } }), ' only this site'),
      h('label', { class: 'muted' }, h('input', { type: 'checkbox', checked: d.showAll, onchange: (e) => { d.showAll = e.target.checked; renderDta(); } }), ' show all links'),
      h('span', { style: 'flex:1' }),
      d.scan && d.scan.running
        ? h('span', null, h('span', { class: 'muted', text: `Looking inside pages ${d.scan.done}/${d.scan.total}… ` }), h('button', { class: 'btn', text: 'Stop', onclick: () => invoke('dta_scan_cancel').then(() => { d.scan.running = false; renderDta(); }) }))
        : h('button', {
          class: 'btn', text: `🔎 Look inside linked pages (${pages.length})`, disabled: !pages.length,
          title: 'Opens each linked page in the background (one level down) and adds its attachments to this list',
          onclick: () => { d.scan = { done: 0, total: pages.length, running: true }; invoke('dta_scan', { pages: pages.map((p) => p.url), referer: d.page.url }).catch(fail); renderDta(); },
        })),
    d.scan && d.scan.total ? h('div', { class: 'prog' }, h('i', { style: `width:${Math.round(100 * d.scan.done / Math.max(1, d.scan.total))}%` })) : null,
    list,
    h('div', { class: 'opts' },
      h('label', null, 'Save in folder', h('div', { class: 'folder-pick' }, folder,
        h('button', { class: 'btn', text: '…', title: 'Choose folder', onclick: async () => { const p = await invoke('pick_folder', { start: d.folder || null }).catch(() => null); if (p) { d.folder = p; folder.value = p; } } }))),
      h('label', null, 'Sub-folder (page name)', sub),
      h('label', null, 'Rename mask', mask),
      h('label', null, 'If the file exists', conflict),
      h('label', null, 'Downloads at the same time', conc)),
    h('div', { class: 'toolbar-row' },
      h('span', { class: 'note', style: 'margin:0', text: 'Ferro downloads with your browser sign-in, continues paused or broken downloads, and keeps going while you browse.' }),
      h('span', { style: 'flex:1' }),
      h('button', {
        class: 'btn primary', text: `⬇ Download ${sel} file${sel === 1 ? '' : 's'}`, disabled: !sel,
        onclick: async () => {
          const items = d.links.filter((l) => d.checked.has(l.url)).map((l) => ({ url: l.url, text: l.text || '', title: d.page.title || '', referer: l.foundOn || d.page.url }));
          const m = mask.value.trim() || '*name*.*ext*';
          const opts = { folder: d.folder.trim(), mask: d.sub.trim() ? `${safeName(d.sub)}\\${m}` : m, conflict: conflict.value, concurrency: Math.max(1, Math.min(10, parseInt(conc.value || '4', 10))) };
          try {
            const n = await invoke('dta_start', { items, opts });
            if (S.settings) { S.settings.dtaMask = m; S.settings.dtaConflict = opts.conflict; S.settings.dtaConcurrency = opts.concurrency; }
            toast(`⬇ ${n} download${n === 1 ? '' : 's'} added`);
            d.tab = 'queue'; renderDta();
          } catch (e) { fail(e); }
        },
      })));
  const rowsNow = () => d.links.filter((l) => d.showAll || matchesDta(l) || d.checked.has(l.url));
  renderListOnly();
}

function renderDtaQueue(body) {
  const d = S.dta;
  const ctl = (action, ids) => invoke('dta_control', { action, ids: ids || [] }).then(() => invoke('dta_list')).then((j) => { d.jobs = j; updateDtaBadge(); renderDta(); }).catch(fail);
  const totalGot = d.jobs.reduce((a, j) => a + (j.got || 0), 0);
  const speed = d.jobs.reduce((a, j) => a + (j.speed || 0), 0);
  const counts = (st) => d.jobs.filter((j) => j.state === st).length;
  const firstPath = (d.jobs.find((j) => j.path) || {}).path;
  put(body, 
    h('div', { class: 'toolbar-row', style: 'margin-top:0' },
      h('b', { text: `${counts('done')} done · ${counts('running')} running · ${counts('queued')} waiting · ${counts('paused')} paused · ${counts('failed')} failed` }),
      h('span', { class: 'muted', text: `${fmtBytes(totalGot)}${speed ? ' · ' + fmtBytes(speed) + '/s' : ''}` }),
      h('span', { style: 'flex:1' }),
      h('button', { class: 'btn', text: '⏸ Pause all', onclick: () => ctl('pause') }),
      h('button', { class: 'btn', text: '▶ Resume all', onclick: () => ctl('resume') }),
      h('button', { class: 'btn', text: '↻ Retry failed', onclick: () => ctl('retry', d.jobs.filter((j) => j.state === 'failed').map((j) => j.id)) }),
      h('button', { class: 'btn', text: 'Clear finished', onclick: () => ctl('remove', d.jobs.filter((j) => j.state === 'done' || j.state === 'skipped').map((j) => j.id)) }),
      firstPath ? h('button', { class: 'btn', text: '📂 Folder', onclick: () => invoke('reveal_path', { path: firstPath }) }) : null),
    d.jobs.length ? null : h('p', { class: 'note', text: 'No downloads yet. Use “Download all — choose” on a page.' }),
    h('div', { class: 'dta-list', style: 'max-height:calc(100vh - 230px)' }, ...d.jobs.slice().reverse().slice(0, 1500).map((j) => {
      const pct = j.total ? Math.min(100, Math.round(100 * j.got / j.total)) : (j.state === 'done' ? 100 : 0);
      const label = { queued: 'waiting', running: j.total ? `${pct}% · ${fmtBytes(j.got)} of ${fmtBytes(j.total)}` : fmtBytes(j.got), paused: `paused · ${fmtBytes(j.got)}`, done: `done · ${fmtBytes(j.got)}`, failed: 'failed', skipped: 'skipped (exists)', cancelled: 'cancelled' }[j.state];
      return h('div', { class: 'job ' + j.state },
        h('div', { class: 'dta-name', title: j.url + (j.path ? '\n→ ' + j.path : '') },
          h('b', { text: j.name || fileOf(j.url) }),
          h('span', { class: 'muted ' + (j.error ? 'st-failed' : ''), text: j.error || j.path || j.url }),
          h('div', { class: 'bar' }, h('i', { style: `width:${pct}%` }))),
        h('span', { class: 'muted st-' + j.state, text: label + (j.state === 'running' && j.speed ? ` · ${fmtBytes(j.speed)}/s` : '') }),
        h('div', { class: 'acts' },
          j.state === 'running' || j.state === 'queued' ? h('button', { class: 'chip', text: '⏸', title: 'Pause', onclick: () => ctl('pause', [j.id]) }) : null,
          j.state === 'paused' ? h('button', { class: 'chip', text: '▶', title: 'Resume', onclick: () => ctl('resume', [j.id]) }) : null,
          j.state === 'failed' || j.state === 'cancelled' ? h('button', { class: 'chip', text: '↻ Retry', onclick: () => ctl('retry', [j.id]) }) : null,
          j.state === 'done' ? h('button', { class: 'chip', text: 'Open', onclick: () => invoke('open_path', { path: j.path }).catch(fail) }) : null,
          j.path ? h('button', { class: 'chip', text: '📂', title: 'Show in folder', onclick: () => invoke('reveal_path', { path: j.path }) }) : null,
          ['queued', 'running', 'paused'].includes(j.state) ? h('button', { class: 'chip danger', text: '✕', title: 'Cancel', onclick: () => ctl('cancel', [j.id]) }) : null));
    })));
}

// ------------------------------------------------------------------ ScrapBook

async function openScrap(tab) {
  const sc = S.scrap;
  sc.tab = tab || sc.tab;
  await openOverlay('scrap');
  sc.items = await invoke('scrap_list').catch(() => sc.items);
  if (sc.tab === 'capture') {
    const t = activeTab();
    sc.opts.title = t ? tabTitle(t) : '';
  }
  renderScrap();
}

async function quickCapture() {
  const t = activeTab();
  if (!t || !/^https?:/.test(t.url) || /\.localhost/.test(t.url)) { toast('Open a web page first, then Ctrl+Shift+S saves it to the ScrapBook.'); return; }
  toast('📚 Saving this page to the ScrapBook…');
  try {
    await invoke('scrap_capture', { opts: { ...S.scrap.opts, selection: false, depth: 0, title: '' } });
  } catch (e) { fail(e); }
}

function folderOptions(selected, exclude) {
  const sc = S.scrap;
  const out = [h('option', { value: '', text: '(top level)', selected: !selected })];
  const walk = (parent, depth) => {
    sc.items.filter((i) => i.kind === 'folder' && i.parent === parent && i.id !== exclude)
      .sort((a, b) => a.title.localeCompare(b.title))
      .forEach((f) => { out.push(h('option', { value: f.id, text: '\u00a0\u00a0'.repeat(depth) + '📁 ' + f.title, selected: f.id === selected })); walk(f.id, depth + 1); });
  };
  walk('', 1);
  return out;
}

function renderScrap() {
  const sc = S.scrap;
  document.querySelectorAll('#scrap-nav button').forEach((b) => b.classList.toggle('on', b.dataset.tab === sc.tab));
  const body = h('div');
  $('#scrap-body').replaceChildren(body);
  if (sc.busy) {
    const b = sc.busy;
    put(body, h('div', { class: 'card' }, h('b', { text: `Capturing… ${b.done} of ${b.total}` }), h('div', { class: 'muted', text: b.current }),
      h('div', { class: 'prog' }, h('i', { style: `width:${Math.round(100 * b.done / Math.max(1, b.total))}%` }))));
  }
  if (sc.tab === 'capture') return renderScrapCapture(body);
  const search = h('input', {
    class: 'big-input', placeholder: 'Search the ScrapBook: titles, notes and the text of saved pages', value: sc.query, spellcheck: 'false',
    oninput: async (e) => { sc.query = e.target.value; sc.results = sc.query.trim() ? await invoke('scrap_search', { query: sc.query }).catch(() => []) : null; drawList(); },
  });
  const list = h('div');
  const row = (it, depth) => {
    const isFolder = it.kind === 'folder';
    const open = sc.open.has(it.id);
    const kids = sc.items.filter((i) => i.parent === it.id);
    const editing = sc.edit === it.id;
    const r = h('div', {
      class: 'tree-row' + (editing ? ' open-edit' : ''), style: `padding-left:${8 + depth * 22}px`,
      onclick: () => {
        if (isFolder) { open ? sc.open.delete(it.id) : sc.open.add(it.id); drawList(); }
        else if (it.kind === 'note') { sc.edit = editing ? null : it.id; drawList(); }
        else invoke('scrap_open', { id: it.id }).then(() => closeOverlay()).catch(fail);
      },
    },
    h('span', { text: isFolder ? (open ? '📂' : '📁') : it.kind === 'note' ? '🗒' : '📄' }),
    h('span', { class: 't', text: it.title, title: it.url || it.title }),
    h('span', { class: 'muted', text: isFolder ? `${kids.length}` : [it.pages > 1 ? `${it.pages} pages` : '', it.size ? fmtBytes(it.size) : '', new Date(it.created * 1000).toLocaleDateString()].filter(Boolean).join(' · ') }),
    h('span', { class: 'acts' },
      h('button', { class: 'chip', text: '✎', title: 'Rename, notes, move', onclick: (e) => { e.stopPropagation(); sc.edit = editing ? null : it.id; drawList(); } }),
      it.url ? h('button', { class: 'chip', text: '↗', title: 'Open the original page', onclick: (e) => { e.stopPropagation(); invoke('navigate_input', { input: it.url, newTab: true }).then(() => closeOverlay()).catch(fail); } }) : null,
      it.kind === 'page' ? h('button', { class: 'chip', text: '📂', title: 'Show the saved files', onclick: (e) => { e.stopPropagation(); invoke('scrap_reveal', { id: it.id }); } }) : null,
      h('button', { class: 'chip danger', text: '🗑', title: 'Delete', onclick: async (e) => {
        e.stopPropagation();
        if (!confirm(isFolder ? `Delete the folder “${it.title}” and everything in it?` : `Delete “${it.title}” from the ScrapBook?`)) return;
        sc.items = await invoke('scrap_delete', { id: it.id }).catch((er) => { fail(er); return sc.items; }); drawList();
      } })));
    const out = [r];
    if (editing) {
      const title = h('input', { value: it.title });
      const notes = h('textarea', { placeholder: 'Notes', rows: it.kind === 'note' ? 10 : 4 });
      notes.value = it.notes || '';
      const parent = h('select', null, ...folderOptions(it.parent, it.id));
      out.push(h('div', { class: 'edit-box', style: `margin-left:${34 + depth * 22}px` }, title, notes,
        h('div', { class: 'toolbar-row', style: 'margin-top:0' }, h('span', { class: 'muted', text: 'Folder' }), parent, h('span', { style: 'flex:1' }),
          h('button', { class: 'btn', text: 'Cancel', onclick: () => { sc.edit = null; drawList(); } }),
          h('button', { class: 'btn primary', text: 'Save', onclick: async () => {
            try { sc.items = await invoke('scrap_update', { id: it.id, title: title.value, notes: notes.value, parent: parent.value }); sc.edit = null; drawList(); } catch (e) { fail(e); }
          } }))));
    }
    if (isFolder && open) {
      sortItems(kids).forEach((k) => out.push(...row(k, depth + 1)));
      if (!kids.length) out.push(h('div', { class: 'muted', style: `padding:4px 0 4px ${40 + depth * 22}px`, text: '(empty)' }));
    }
    return out;
  };
  const sortItems = (arr) => arr.slice().sort((a, b) => (a.kind === 'folder') !== (b.kind === 'folder') ? (a.kind === 'folder' ? -1 : 1) : (a.kind === 'folder' ? a.title.localeCompare(b.title) : b.created - a.created));
  const drawList = () => {
    if (sc.results) {
      const byId = Object.fromEntries(sc.items.map((i) => [i.id, i]));
      swap(list, ...(sc.results.length ? sc.results.map((r) => {
        const it = byId[r.id];
        if (!it) return null;
        return h('div', null, ...row(it, 0), r.snippet ? h('div', { class: 'muted', style: 'margin:-2px 0 8px 40px;font-size:12px', text: '…' + r.snippet + '…' }) : null);
      }) : [h('p', { class: 'note', text: 'Nothing found.' })]));
      return;
    }
    const top = sortItems(sc.items.filter((i) => !i.parent || !sc.items.some((f) => f.id === i.parent)));
    swap(list, ...(top.length ? top.flatMap((it) => row(it, 0)) : [h('p', { class: 'note', text: 'Nothing saved yet. Open a page and press 📚 → Capture (or Ctrl+Shift+S).' })]));
  };
  put(body, search,
    h('div', { class: 'toolbar-row' },
      h('button', { class: 'btn', text: '+ Folder', onclick: async () => { const t = prompt('Folder name'); if (t) { sc.items = await invoke('scrap_new_folder', { title: t, parent: '' }).catch((e) => { fail(e); return sc.items; }); drawList(); } } }),
      h('button', { class: 'btn', text: '+ Note', onclick: async () => { sc.items = await invoke('scrap_new_note', { title: 'Note ' + new Date().toLocaleString(), parent: '', notes: '' }).catch((e) => { fail(e); return sc.items; }); sc.edit = sc.items[sc.items.length - 1].id; drawList(); } }),
      h('span', { style: 'flex:1' }),
      h('span', { class: 'muted', text: `${sc.items.filter((i) => i.kind === 'page').length} pages saved` }),
      h('button', { class: 'btn primary', text: '📚 Capture this page', onclick: () => openScrap('capture') })),
    list);
  drawList();
  setTimeout(() => search.focus(), 30);
}

function renderScrapCapture(body) {
  const sc = S.scrap;
  const o = sc.opts;
  const t = activeTab();
  const ok = t && /^https?:/.test(t.url) && !/\.localhost/.test(t.url);
  const title = h('input', { class: 'big-input', value: o.title, oninput: (e) => { o.title = e.target.value; } });
  put(body, 
    ok ? null : h('p', { class: 'warn-text', text: 'Open a web page first (saved copies and built-in pages can’t be captured).' }),
    h('div', { class: 'muted', style: 'margin-bottom:6px', text: t ? (t.snapshotOf || t.url) : '' }),
    title,
    h('div', { class: 'opts' },
      h('label', null, 'Save into', h('select', { onchange: (e) => { o.folder = e.target.value; } }, ...folderOptions(o.folder))),
      h('label', null, 'What', h('select', { onchange: (e) => { o.selection = e.target.value === 'sel'; } },
        h('option', { value: 'page', text: 'The whole page', selected: !o.selection }),
        h('option', { value: 'sel', text: 'Only the text I selected', selected: o.selection }))),
      h('label', null, 'Also save the pages it links to', h('select', { onchange: (e) => { o.depth = parseInt(e.target.value, 10); } },
        ...[[0, 'No, only this page'], [1, '1 level (pages linked from here)'], [2, '2 levels'], [3, '3 levels']].map(([v, txt]) => h('option', { value: String(v), text: txt, selected: o.depth === v })))),
      h('label', null, 'At most (pages)', h('input', { type: 'number', min: '1', max: '300', value: String(o.maxPages), oninput: (e) => { o.maxPages = Math.max(1, parseInt(e.target.value || '30', 10)); } }))),
    h('label', { class: 'muted', style: 'display:block;margin-top:10px' }, h('input', { type: 'checkbox', checked: o.sameSite, onchange: (e) => { o.sameSite = e.target.checked; } }), ' Only linked pages on the same site (recommended)'),
    h('p', { class: 'note', text: 'Pictures and styles are saved with the page, scripts are left out, so it opens offline exactly as it looks now. Linked pages are opened invisibly one by one and their links point to each other. On saved pages a small toolbar lets you highlight, add sticky notes and remove parts.' }),
    h('div', { class: 'toolbar-row' }, h('span', { style: 'flex:1' }),
      h('button', { class: 'btn primary', text: sc.busy ? 'Capturing…' : '📚 Capture', disabled: !ok || !!sc.busy, onclick: async () => {
        sc.busy = { done: 0, total: 1, current: t.url };
        renderScrap();
        try { await invoke('scrap_capture', { opts: { folder: o.folder, selection: o.selection, depth: o.depth, sameSite: o.sameSite, maxPages: o.maxPages, title: o.title } }); }
        catch (e) { sc.busy = null; renderScrap(); fail(e); }
      } })));
}

// ------------------------------------------------------------------ offline AI (Ollama)

const AI_ACTIONS = [
  ['improve', '✨ Improve mail'], ['fix', 'Fix spelling & grammar'], ['formal', 'More formal'], ['shorter', 'Shorter'],
  ['friendly', 'Friendlier'], ['reply', '↩ Write a reply'], ['summary', 'Summarise'], ['translate', 'Translate to English'],
];
const renderAiSoon = soon(() => renderAiOutputOnly());

async function openAi(grab) {
  const a = S.ai;
  if (grab) invoke('ai_grab').catch(() => {});
  await openOverlay('ai');
  renderAi();
  refreshAiStatus();
}

async function refreshAiStatus() {
  const a = S.ai;
  $('#ai-status').textContent = 'checking Ollama…';
  a.status = await invoke('ai_status').catch(() => null);
  const st = a.status;
  $('#ai-status').textContent = !st ? '' : st.running ? `● Ollama ${st.version || ''} · ${st.model || 'no model'}` : st.message;
  if (st && st.running && st.model) invoke('ai_preload').catch(() => {});
  if (S.overlay === 'ai') renderAi();
}

function aiRun(mode) {
  const a = S.ai;
  if (!a.source.trim()) { toast('Type or paste your text on the left (or press “Take from page”).'); return; }
  a.id = Date.now();
  a.lastMode = mode;
  a.out = '';
  a.busy = true;
  invoke('ai_run', { req: { id: a.id, mode, text: a.source, instruction: a.instr, history: [] } }).catch((e) => { a.busy = false; fail(e); });
  renderAi();
}

function renderAi() {
  const a = S.ai;
  document.querySelectorAll('#ai-nav button').forEach((b) => b.classList.toggle('on', b.dataset.tab === a.tab));
  const body = h('div');
  $('#ai-body').replaceChildren(body);
  const st = a.status;
  if (st && (!st.running || !st.model)) {
    put(body, h('div', { class: 'card' },
      h('b', { text: st.running ? 'Ollama has no model yet' : 'The offline AI (Ollama) is not running' }),
      h('div', { class: 'muted', text: st.message }),
      st.folder ? h('div', { class: 'muted', text: 'Linked folder: ' + st.folder }) : null,
      h('div', { class: 'toolbar-row' },
        h('button', { class: 'btn primary', text: st.folder ? 'Link another folder…' : 'Link Ollama folder…', title: 'Choose the folder with ollama.exe / RUN-PORTABLE.bat (e.g. “Offline Chatgpt AI”)', onclick: async () => {
          try { const msg = await invoke('ai_link_folder', { path: null }); if (msg) toast(msg.split('\n')[0]); setTimeout(refreshAiStatus, 4000); } catch (e) { fail(e); }
        } }),
        st.startCmd && !st.running ? h('button', { class: 'btn', text: st.starting ? 'Starting…' : '▶ Start Ollama', onclick: () => invoke('ai_start').then(() => { toast('Starting Ollama…'); setTimeout(refreshAiStatus, 5000); }).catch(fail) }) : null,
        st.running && !st.models.length && st.importBat ? h('button', { class: 'btn', text: 'Run IMPORT-MODEL.bat', onclick: () => invoke('ai_import').then(() => toast('Importing — wait for the black window to finish, then press Check again.')).catch(fail) }) : null,
        h('button', { class: 'btn', text: 'Check again', onclick: refreshAiStatus }))));
  } else if (st && st.models.length > 1) {
    put(body, h('div', { class: 'toolbar-row', style: 'margin-top:0;margin-bottom:8px' }, h('span', { class: 'muted', text: 'Model' }),
      h('select', { onchange: (e) => invoke('ai_set_model', { model: e.target.value }).then(refreshAiStatus) }, ...st.models.map((m) => h('option', { value: m, text: m, selected: m === st.model })))));
  }
  if (a.tab === 'chat') return renderAiChat(body);
  const kindLabel = { field: 'from the text box you were typing in', 'field-sel': 'the part you selected in the text box', rich: 'from the mail editor', 'rich-sel': 'the part you selected in the editor', selection: 'selected on the page (read-only: use Copy)', none: '' }[a.sourceKind] || '';
  const src = h('textarea', { class: 'ai-text', placeholder: 'Your text. Click in the mail you are writing and press ✨ (Ctrl+Shift+E), or paste it here.', oninput: (e) => { a.source = e.target.value; } });
  src.value = a.source;
  const out = h('textarea', { class: 'ai-out' + (a.busy ? ' busy' : ''), id: 'ai-out', placeholder: 'The AI’s version appears here. You can edit it before using it.', oninput: (e) => { a.out = e.target.value; } });
  out.value = a.out;
  const instr = h('input', { class: 'big-input', style: 'height:36px;font-size:14px;flex:1;width:auto', placeholder: 'Or tell the AI what to do, e.g. “confirm we will deliver the spares on Friday, ask for the PO number”', value: a.instr, oninput: (e) => { a.instr = e.target.value; }, onkeydown: (e) => { if (e.key === 'Enter') aiRun('custom'); } });
  put(body, 
    h('div', { class: 'ai-acts' }, ...AI_ACTIONS.map(([m, label]) => h('button', { class: 'btn' + (m === 'improve' ? ' primary' : ''), text: label, disabled: a.busy, onclick: () => aiRun(m) })),
      a.busy ? h('button', { class: 'btn danger', text: '■ Stop', onclick: () => invoke('ai_stop').then(() => { a.busy = false; renderAi(); }) }) : null),
    h('div', { class: 'toolbar-row', style: 'margin:0 0 10px' }, instr, h('button', { class: 'btn', text: 'Run', disabled: a.busy, onclick: () => aiRun('custom') })),
    h('div', { class: 'ai-cols' },
      h('div', null,
        h('div', { class: 'toolbar-row', style: 'margin:0 0 6px' }, h('b', { text: 'Your text' }), h('span', { class: 'muted', text: kindLabel }), h('span', { style: 'flex:1' }),
          h('button', { class: 'btn', text: '⟳ Take from page', title: 'Reads the text box you clicked in, or the text you selected', onclick: () => invoke('ai_grab').catch(fail) })),
        src),
      h('div', null,
        h('div', { class: 'toolbar-row', style: 'margin:0 0 6px' }, h('b', { text: a.busy ? 'AI is writing…' : 'AI suggestion' }), h('span', { style: 'flex:1' }),
          h('button', { class: 'btn primary', id: 'ai-replace', text: a.sourceKind && a.sourceKind.endsWith('sel') ? '⤵ Replace selection in page' : '⤵ Replace in page', disabled: !a.out || a.busy || !a.editable, title: 'Puts this text back into the mail you are writing', onclick: () => invoke('ai_apply', { text: a.out }).then(() => { closeOverlay(); toast('✨ Text replaced — Ctrl+Z in the page undoes it.'); }).catch(fail) }),
          h('button', { class: 'btn', text: 'Copy', disabled: !a.out, onclick: () => invoke('use_text', { text: a.out, mode: 'copy' }).then(() => toast('Copied')).catch(fail) }),
          h('button', { class: 'btn', text: '📱', title: 'Send to phone', disabled: !a.out, onclick: () => sendToPhone(a.out) }),
          h('button', { class: 'btn', text: '⇦ Use as my text', disabled: !a.out || a.busy, onclick: () => { a.source = a.out; a.out = ''; renderAi(); } })),
        out)));
  if (a.busy) setTimeout(() => { out.scrollTop = out.scrollHeight; }, 0);
}

function renderAiOutputOnly() {
  const a = S.ai;
  const out = $('#ai-out');
  if (a.tab !== 'write' || !out) { renderAi(); return; }
  out.value = a.out;
  out.classList.toggle('busy', a.busy);
  out.scrollTop = out.scrollHeight;
  if (!a.busy) renderAi();
}

function renderAiChat(body) {
  const a = S.ai;
  const log = h('div', { class: 'chat-log' }, ...(a.chat.length ? a.chat.map((m) => h('div', { class: 'msg ' + m.role, text: m.content || '…' })) : [h('p', { class: 'note', text: 'Ask anything — it runs on this PC, offline. E.g. “Draft a delay notice to the charterers: ETA Rotterdam slips 12 h due to fuel pump repair.”' })]));
  const input = h('textarea', { class: 'ai-text', style: 'min-height:70px;height:80px', placeholder: 'Message (Enter to send, Shift+Enter for a new line)' });
  input.value = a.chatInput;
  const send = () => {
    const text = input.value.trim();
    if (!text || a.busy) return;
    const history = a.chat.map((m) => ({ role: m.role, content: m.content }));
    a.chat.push({ role: 'user', content: text }, { role: 'assistant', content: '' });
    a.chatInput = '';
    a.busy = true;
    a.chatId = Date.now();
    invoke('ai_run', { req: { id: a.chatId, mode: 'chat', text, instruction: '', history } }).catch((e) => { a.busy = false; fail(e); });
    renderAi();
  };
  input.addEventListener('input', () => { a.chatInput = input.value; });
  input.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } });
  put(body, log,
    h('div', { class: 'toolbar-row' }, input),
    h('div', { class: 'toolbar-row', style: 'margin-top:6px' },
      h('button', { class: 'btn', text: 'New chat', onclick: () => { a.chat = []; renderAi(); } }),
      a.chat.length ? h('button', { class: 'btn', text: 'Copy last answer', onclick: () => { const last = [...a.chat].reverse().find((m) => m.role === 'assistant'); if (last) invoke('use_text', { text: last.content, mode: 'copy' }).then(() => toast('Copied')); } }) : null,
      h('span', { style: 'flex:1' }),
      a.busy ? h('button', { class: 'btn danger', text: '■ Stop', onclick: () => invoke('ai_stop').then(() => { a.busy = false; renderAi(); }) }) : null,
      h('button', { class: 'btn primary', text: 'Send', disabled: a.busy, onclick: send })));
  setTimeout(() => { log.scrollTop = log.scrollHeight; if (!a.busy) input.focus(); }, 0);
}

// ------------------------------------------------------------------ settings panel

async function openSettings(tab) {
  if (tab) S.settingsTab = tab;
  if (S.settingsTab === 'favorites') S.favDraft = S.favorites.map((f) => ({ ...f }));
  await openOverlay('settings');
  renderSettings();
}

function renderSettings() {
  document.querySelectorAll('#settings-nav button').forEach((b) => b.classList.toggle('on', b.dataset.tab === S.settingsTab));
  // fresh container each time, so a slow async render of a previous tab can't append here
  const body = h('div');
  $('#settings-body').replaceChildren(body);
  ({ favorites: renderFavEditor, logins: renderLogins, index: renderIndexTab, settings: renderSettingsForm, help: renderHelp })[S.settingsTab](body);
}

function field(label, input, help) {
  return h('div', { class: 'field' }, h('label', { text: label }), input, help ? h('div', { class: 'help', text: help }) : null);
}

// ---- favourites
function renderFavEditor(body) {
  const rows = S.favDraft.map((f, i) => h('tr', null,
    h('td', { class: 'muted', text: i < 9 ? `Alt+${i + 1}` : '' }),
    h('td', null, h('input', { type: 'text', value: f.name, placeholder: 'Name', oninput: (e) => { f.name = e.target.value; } })),
    h('td', null, h('input', { type: 'text', value: f.target, placeholder: 'https://…  \\\\server\\share  C:\\Tools\\app.exe', oninput: (e) => { f.target = e.target.value; f.kind = 'auto'; } })),
    h('td', null, h('input', { type: 'text', value: f.keyword, placeholder: 'keyword', oninput: (e) => { f.keyword = e.target.value; } })),
    h('td', null, h('input', { type: 'text', value: f.args, placeholder: 'program args', oninput: (e) => { f.args = e.target.value; } })),
    h('td', { title: 'Keep pre-loaded in the background so it opens instantly (web pages only)' },
      h('input', { type: 'checkbox', checked: !!f.warm, onchange: (e) => { f.warm = e.target.checked; } })),
    h('td', { class: 'row-actions' },
      h('button', { class: 'mini', title: 'Move up', text: '↑', onclick: () => { if (i > 0) { [S.favDraft[i - 1], S.favDraft[i]] = [S.favDraft[i], S.favDraft[i - 1]]; renderSettings(); } } }),
      h('button', { class: 'mini', title: 'Move down', text: '↓', onclick: () => { if (i < S.favDraft.length - 1) { [S.favDraft[i + 1], S.favDraft[i]] = [S.favDraft[i], S.favDraft[i + 1]]; renderSettings(); } } }),
      h('button', { class: 'mini', title: 'Remove', text: '✕', onclick: () => { S.favDraft.splice(i, 1); renderSettings(); } }))));
  body.append(
    h('p', { class: 'note', text: 'Favourites can be web pages, folders (opened in Explorer) or programs (.exe, .bat, .lnk…). The first nine open with Alt+1…Alt+9; a keyword opens it from the address bar. ⚡ = kept pre-loaded for instant opening.' }),
    h('table', { class: 'edit' },
      h('thead', null, h('tr', null, ['', 'Name', 'Address / folder / program', 'Keyword', 'Arguments', '⚡', ''].map((t) => h('th', { text: t })))),
      h('tbody', null, rows)),
    h('div', { class: 'toolbar-row' },
      h('button', { class: 'btn', text: '+ Add', onclick: () => { S.favDraft.push({ id: '', name: '', target: '', kind: 'auto', keyword: '', args: '', warm: false }); renderSettings(); } }),
      h('span', { style: 'flex:1' }),
      h('button', { class: 'btn', text: 'Revert', onclick: () => { S.favDraft = S.favorites.map((f) => ({ ...f })); renderSettings(); } }),
      h('button', {
        class: 'btn primary', text: 'Save favourites',
        onclick: async () => {
          try {
            const saved = await invoke('save_favorites', { favorites: S.favDraft });
            S.favorites = saved; S.favDraft = saved.map((f) => ({ ...f }));
            renderFavs(); renderSettings(); toast('Favourites saved');
          } catch (e) { fail(e); }
        },
      })));
}

// ---- auto-login
async function renderLogins(body) {
  try { S.logins = await invoke('list_logins'); } catch (e) { S.logins = []; }
  const draft = S.editingLogin || { id: '', urlPrefix: '', username: '', password: '', usernameSelector: '', passwordSelector: '', submitSelector: '', autoSubmit: true };
  const inp = (key, ph, type) => h('input', { type: type || 'text', value: draft[key] || '', placeholder: ph || '', oninput: (e) => { draft[key] = e.target.value; } });
  body.append(
    h('p', { class: 'note', text: 'Saved logins are filled in automatically (and optionally submitted) when the page loads. Passwords are kept in the Windows Credential Manager, not in Ferro\'s files. For intranet sites that use Windows sign-in (NTLM / Kerberos), add the hosts under Settings → “Windows single sign-on hosts” instead — no password needed.' }),
    h('div', { class: 'section-title', text: `Saved logins (${S.logins.length})` }),
    ...(S.logins.length ? S.logins.map((l) => h('div', { class: 'login-row' },
      h('div', { class: 'grow', title: l.urlPrefix }, h('b', { text: l.username || '(no username)' }), ' — ', l.urlPrefix),
      l.autoSubmit ? h('span', { class: 'pill', text: 'auto sign-in' }) : h('span', { class: 'pill', text: 'fill only' }),
      h('button', { class: 'btn', text: 'Edit', onclick: () => { S.editingLogin = { ...l, password: '' }; renderSettings(); } }),
      h('button', {
        class: 'btn danger', text: 'Delete',
        onclick: async () => { try { S.logins = await invoke('delete_login', { id: l.id }); renderSettings(); } catch (e) { fail(e); } },
      }))) : [h('p', { class: 'muted', text: 'None yet. Sign in to a site and Ferro will offer to save it, or add one below.' })]),
    h('div', { class: 'section-title', text: draft.id ? 'Edit login' : 'Add a login' }),
    h('div', { class: 'card' },
      h('div', { class: 'grid-form' },
        field('Login page address', inp('urlPrefix', 'https://portal.corp.local/login'), 'Filled on this site (same scheme, host and port) under this path.'),
        field('Username', inp('username', 'jdoe or jdoe@corp.com')),
        field(draft.id ? 'Password (leave empty to keep)' : 'Password', inp('password', '', 'password')),
        h('div', { class: 'field check' }, h('label', null,
          h('input', { type: 'checkbox', checked: !!draft.autoSubmit, onchange: (e) => { draft.autoSubmit = e.target.checked; } }),
          'Sign in automatically (press the login button)'))),
      h('details', null, h('summary', { text: 'Advanced: CSS selectors (only if the page is unusual)' }),
        h('div', { class: 'grid-form' },
          field('Username field', inp('usernameSelector', '#username')),
          field('Password field', inp('passwordSelector', '#password')),
          field('Login button', inp('submitSelector', 'button[type=submit]')))),
      h('div', { class: 'toolbar-row' },
        draft.id ? h('button', { class: 'btn', text: 'Cancel', onclick: () => { S.editingLogin = null; renderSettings(); } }) : null,
        h('button', {
          class: 'btn primary', text: draft.id ? 'Save changes' : 'Add login',
          onclick: async () => {
            try {
              S.logins = await invoke('save_login', { login: draft });
              S.editingLogin = null; toast('Login saved'); renderSettings();
            } catch (e) { fail(e); }
          },
        }))));
}

// ---- index
async function renderIndexTab(body) {
  let pages = 0;
  try { pages = (await invoke('index_stats')).pages; } catch (e) { /* ignore */ }
  body.append(
    h('div', { class: 'section-title', text: `${pages.toLocaleString()} pages in your local index` }),
    h('p', { class: 'note', text: 'Every page you open is indexed automatically. To also index the pages a page links to (one level down, including linked PDF, Word, Excel and CSV files), open it and press 🔍 → “Index linked pages”. Nothing leaves your computer.' }),
    h('div', { class: 'toolbar-row' },
      h('button', { class: 'btn primary', text: 'Search the index', onclick: () => openSearch() }),
      h('button', {
        class: 'btn danger', text: 'Clear index',
        onclick: async () => { if (confirm('Delete the whole search index? Pages are re-indexed as you browse.')) { await invoke('clear_index').catch(fail); renderSettings(); } },
      }),
      h('button', {
        class: 'btn danger', text: 'Clear saved copies',
        onclick: async () => { if (confirm('Delete the saved copies of slow pages? They are made again as you browse.')) { await invoke('clear_snapshots').catch(fail); toast('Saved copies deleted'); } },
      }),
      h('button', {
        class: 'btn danger', text: 'Clear history',
        onclick: async () => { if (confirm('Delete browsing history (used for suggestions and pre-loading)?')) { await invoke('clear_history').catch(fail); toast('History cleared'); } },
      })));
}

// ---- settings
const SETTINGS_FORM = [
  ['General', [
    ['homePage', 'text', 'Home page', 'Empty = Ferro new-tab page'],
    ['searchEngine', 'text', 'Web search URL', '%s is replaced by your search'],
    ['restoreSession', 'bool', 'Reopen tabs from last time'],
  ]],
  ['Intranet & speed', [
    ['trustedHosts', 'list', 'Trusted intranet hosts', 'One per line, * wildcard (e.g. *.corp.local, intranet, 10.20.*). Pages here may open folders without asking, are pre-rendered on hover and can be pre-loaded.'],
    ['integratedAuthHosts', 'list', 'Windows single sign-on hosts', 'NTLM / Kerberos auto-login, e.g. *.corp.local. Restart needed.'],
    ['warmTabCount', 'number', 'Pages kept pre-loaded in memory', 'Favourites marked ⚡ first, then your most-used intranet pages. Normal pages ~50–150 MB RAM each; a big ISM report ~650 MB, so very big pages use saved copies instead unless you mark them ⚡.'],
    ['warmRefreshMinutes', 'number', 'Refresh pre-loaded pages every (minutes)'],
    ['prefetchLinks', 'bool', 'Prefetch links when you hover them'],
    ['prerenderTrusted', 'bool', 'Fully pre-render intranet links on hover'],
    ['snapshotsEnabled', 'bool', 'Instant saved copies of slow intranet pages', 'Reopening a slow page shows the last copy at once; the live page replaces it when ready.'],
    ['snapshotMinLoadMs', 'number', 'A page is “slow” from (ms)'],
    ['snapshotMaxMb', 'number', 'Disk space for saved copies (MB)'],
    ['diskCacheMb', 'number', 'Disk cache (MB)', 'Restart needed.'],
    ['gpuFlags', 'bool', 'Extra GPU rasterisation (restart needed)'],
  ]],
  ['Indexing', [
    ['indexingEnabled', 'bool', 'Index pages I visit'],
    ['autoCrawl', 'bool', 'Automatically index linked pages of every page', 'Off = only when you press “Index linked pages” (🔍). Automatic adds load on intranet servers.'],
    ['indexDocuments', 'bool', 'Index linked PDF / Word / Excel / CSV files'],
    ['crawlCrossOrigin', 'bool', 'Follow links to other sites too (fetched without your cookies)'],
    ['crawlMaxLinks', 'number', 'Linked pages per indexing run'],
    ['crawlRefreshHours', 'number', 'Re-index a linked page after (hours)'],
    ['crawlSkipPatterns', 'list', 'Never follow links containing', 'Protects against links that do something (logout, delete…).'],
    ['indexExcludeHosts', 'list', 'Never index these hosts'],
  ]],
  ['Documents & programs', [
    ['docViewerEnabled', 'bool', 'Show PDF / Word / Excel / CSV inside the browser'],
    ['launchPolicy', 'select', 'When an intranet page opens a program', null, [['alwaysAsk', 'Always ask me'], ['trustedNoPrompt', 'Run without asking on trusted hosts']]],
    ['allowedPrograms', 'list', 'Programs trusted hosts may start without asking', 'Full paths, * wildcard allowed (e.g. \\\\server\\tools\\*.exe).'],
  ]],
  ['Logins', [
    ['offerSaveLogins', 'bool', 'Offer to save passwords'],
    ['neverSaveHosts', 'list', 'Never offer for these hosts'],
  ]],
  ['Download all', [
    ['dtaFolder', 'text', 'Default folder', 'Empty = your Downloads folder.'],
    ['dtaConcurrency', 'number', 'Downloads at the same time'],
  ]],
  ['Offline AI (Ollama)', [
    ['aiUrl', 'text', 'Ollama address', 'Normally http://127.0.0.1:11434'],
    ['aiAutostart', 'bool', 'Start Ollama together with Ferro', 'Uses the folder linked in ✨ AI.'],
    ['aiCtx', 'number', 'Context size (tokens)', '8192 handles long mail threads; lower = less memory.'],
    ['aiExtra', 'text', 'Always tell the AI', 'e.g. “Sign as Chief Engineer, MV LENA RIVER. British English.”'],
  ]],
  ['VMA Search', [
    ['vmaSearchAuto', 'bool', 'Show the VMA Search bar on VMA pages', 'Your VMA Search v10.5 bar, built in. 🔍 / Ctrl+K opens it on any intranet list page.'],
    ['vmaSearchHosts', 'list', 'Show it automatically on these hosts', 'One per line, * wildcard (default: vma).'],
  ]],
  ['Clipboard & phone', [
    ['clipboardWatchAll', 'bool', 'Also keep text copied in other programs', 'Off = only text copied inside Ferro (and texts from your phone).'],
    ['shortcutsAllSites', 'bool', 'Shortcut words on all websites', 'Off = only on intranet pages, so outside websites never see your saved texts.'],
    ['localsendEnabled', 'bool', 'LocalSend: show Ferro on phones in the network', 'Restart needed. Windows asks once to allow Ferro through the firewall — allow it for private networks.'],
    ['localsendName', 'text', 'Name shown on the phone', 'Empty = Ferro (computer name). Restart needed.'],
    ['localsendAutoCopy', 'bool', 'Put text from the phone straight on the clipboard'],
    ['localsendAcceptFiles', 'bool', 'Accept files and photos from the phone (saved to Downloads\\LocalSend)'],
    ['localsendNetwork', 'select', 'LocalSend network', 'Wi-Fi only keeps the phone off the ship / office LAN.', [['wifi', 'Wi-Fi and PC hotspot only'], ['all', 'All networks (LAN too)']]],
    ['localsendAutoHotspot', 'bool', 'Start the PC hotspot when Wi-Fi is not connected', 'So the iPhone can always reach Ferro, without internet.'],
    ['localsendAutoPaste', 'bool', 'Type text from the phone straight into the text box you are in', 'Off = it pops up with a “Paste into page” button.'],
  ]],
];

async function renderSettingsForm(body) {
  try { S.settings = await invoke('get_settings'); } catch (e) { /* keep last */ }
  const draft = { ...S.settings };
  const loc = await invoke('data_location').catch(() => null);
  if (loc) {
    body.append(h('div', { class: 'card' },
      h('b', { text: loc.portable ? 'Portable: everything is saved next to Ferro' : 'Data folder' }),
      h('div', { class: 'muted', text: loc.folder }),
      h('div', { class: 'note', text: loc.portable
        ? 'Settings, favourites, saved passwords, clipboard, index and saved copies live in this FerroData folder. Copy ferro-browser.exe together with FerroData (e.g. to a pen drive) and everything continues on the other PC. Anyone who has the folder can read the saved passwords — keep the pen drive safe.'
        : 'Ferro is installed under Program Files, so data is kept in your Windows profile. For a pen-drive copy, put ferro-browser.exe in any normal folder (or on the pen drive) — it then keeps everything in a FerroData folder next to itself.' }),
      h('div', { class: 'toolbar-row' }, h('button', { class: 'btn', text: 'Open folder', onclick: () => invoke('open_path', { path: loc.folder }).catch(fail) }))));
  }
  for (const [section, fields] of SETTINGS_FORM) {
    body.append(h('div', { class: 'section-title', text: section }));
    const grid = h('div', { class: 'grid-form' });
    for (const [key, type, label, help, options] of fields) {
      let input;
      if (type === 'bool') {
        grid.append(h('div', { class: 'field check' }, h('label', null,
          h('input', { type: 'checkbox', checked: !!draft[key], onchange: (e) => { draft[key] = e.target.checked; } }), label),
        help ? h('div', { class: 'help', text: help }) : null));
        continue;
      }
      if (type === 'list') {
        input = h('textarea', { spellcheck: 'false', oninput: (e) => { draft[key] = e.target.value.split('\n').map((s) => s.trim()).filter(Boolean); } });
        input.value = (draft[key] || []).join('\n');
      } else if (type === 'number') {
        input = h('input', { type: 'number', value: String(draft[key] ?? 0), min: '0', oninput: (e) => { draft[key] = Math.max(0, parseInt(e.target.value || '0', 10)); } });
      } else if (type === 'select') {
        input = h('select', { onchange: (e) => { draft[key] = e.target.value; } },
          options.map(([v, t]) => h('option', { value: v, selected: draft[key] === v, text: t })));
      } else {
        input = h('input', { type: 'text', value: draft[key] || '', oninput: (e) => { draft[key] = e.target.value; } });
      }
      grid.append(field(label, input, help));
    }
    body.append(grid);
  }
  body.append(h('div', { class: 'toolbar-row' },
    h('span', { style: 'flex:1' }),
    h('button', {
      class: 'btn primary', text: 'Save settings',
      onclick: async () => {
        try {
          const restart = await invoke('save_settings', { settings: draft });
          S.settings = draft;
          toast(restart ? 'Saved. Restart Ferro to apply cache / GPU / single sign-on changes.' : 'Settings saved. New tabs use them right away.');
        } catch (e) { fail(e); }
      },
    })));
}

// ---- help
function renderHelp(body) {
  const keys = [
    ['Ctrl+T', 'New tab'], ['Ctrl+W', 'Close tab'], ['Ctrl+Tab / Ctrl+Shift+Tab', 'Next / previous tab'],
    ['Ctrl+L', 'Address bar'], ['Ctrl+K / Ctrl+E', 'Search: VMA Search bar on VMA pages, otherwise Ferro index (Shift+click 🔍 = Ferro index)'],
    ['Ctrl+D', 'Add page to favourites'], ['Alt+1 … Alt+9', 'Open favourite 1–9'],
    ['Alt+Enter in address bar', 'Open in new tab'], ['Ctrl+F', 'Find in page'], ['Ctrl + / Ctrl − / Ctrl+0', 'Zoom'],
    ['F5', 'Reload'], ['Alt+← / Alt+→', 'Back / forward'], ['F12', 'Developer tools'], ['Middle-click / Ctrl+click', 'Open link in background tab'],
    ['Ctrl+\\', 'Split view on / off (opens this page again on the right)'], ['Ctrl+Shift+V', 'Clipboard history, shortcut words, phone'],
    ['word + Space / Tab', 'Expand a shortcut word in any text box (intranet pages)'],
    ['Ctrl+Shift+E', '✨ Offline AI: improve the mail you are typing'], ['Ctrl+Shift+D', 'Download all links / attachments of the page'],
    ['Ctrl+Shift+S', 'Save the page to the ScrapBook'],
  ];
  body.append(
    h('table', { class: 'keys' }, keys.map(([k, d]) => h('tr', null, h('td', null, h('kbd', { text: k })), h('td', { text: d })))),
    h('div', { class: 'section-title', text: 'Tips' }),
    h('p', { class: 'note', text: 'Type \\\\server\\share or C:\\Folder in the address bar to open it in Explorer; type a path to an .exe to run it. Links to file:// or \\\\server paths on intranet pages open Explorer directly (trusted hosts) or after asking.' }),
    h('p', { class: 'note', text: 'Word files (.docx), Excel (.xlsx/.xls/.ods), CSV and PDF open in the built-in viewer. For .doc/.ppt/.pptx previews install LibreOffice.' }));
}

// ------------------------------------------------------------------ prompts (launch / save login)

function enqueueDialog(d) {
  S.dialogs.push(d);
  if (!S.dialog) nextDialog();
}

function nextDialog() {
  if (S.dialog || !S.dialogs.length) return;
  S.dialog = S.dialogs.shift();
  renderDialog(S.dialog);
  openOverlay('dialog');
}

async function finishDialog() {
  S.dialog = null;
  if (S.dialogs.length) nextDialog();
  else await closeOverlay(true);
}

async function answerLaunch(d, decision) {
  await finishDialog();
  invoke('resolve_launch', { id: d.id, decision }).catch(fail);
}

async function answerLogin(d, decision) {
  await finishDialog();
  invoke('resolve_save_login', { id: d.id, decision }).then(() => {
    if (decision.startsWith('save')) toast('Login saved');
  }).catch(fail);
}

function renderDialog(d) {
  const box = $('#dialog-box');
  if (d.type === 'launch') {
    const what = { folder: 'open this folder', program: 'run this program', document: 'open this document', file: 'open this file' }[d.kind] || 'open this';
    const cancel = h('button', { text: 'Cancel', onclick: () => answerLaunch(d, 'deny') });
    box.replaceChildren(
      h('div', { class: 'dlg-icon ' + d.kind }, icon(d.kind === 'program' ? 'app' : d.kind === 'folder' ? 'folder' : 'file')),
      h('h2', { text: `${d.host || 'A page'} wants to ${what}` }),
      h('code', { class: 'path', text: d.path }),
      d.kind === 'program' ? h('p', { class: 'warn', text: 'Only run programs you recognise — they run with your Windows permissions.' }) : null,
      h('div', { class: 'actions' },
        h('button', { class: 'primary', text: d.kind === 'program' ? 'Run' : 'Open', onclick: () => answerLaunch(d, 'allow') }),
        d.host ? h('button', {
          text: d.kind === 'program' ? 'Run, and always allow this program from intranet pages' : `Open, and trust ${d.host}`,
          onclick: () => answerLaunch(d, 'always'),
        }) : null,
        cancel));
    setTimeout(() => (d.kind === 'program' ? cancel : $('#dialog-box .primary')).focus(), 30);
  } else if (d.type === 'login') {
    box.replaceChildren(
      h('div', { class: 'dlg-icon' }, icon('lock')),
      h('h2', { text: d.update ? `Update saved password for ${d.origin}?` : `Save password for ${d.origin}?` }),
      h('p', null, 'User: ', h('b', { text: d.username || '(none)' })),
      h('div', { class: 'actions' },
        h('button', { class: 'primary', text: 'Save', onclick: () => answerLogin(d, 'save') }),
        h('button', { text: 'Save & sign in automatically', onclick: () => answerLogin(d, 'save-auto') }),
        h('button', { text: 'Never for this site', onclick: () => answerLogin(d, 'never') }),
        h('button', { text: 'Not now', onclick: () => answerLogin(d, 'dismiss') })));
    setTimeout(() => $('#dialog-box .primary').focus(), 30);
  }
}

// ------------------------------------------------------------------ keyboard

document.addEventListener('keydown', (e) => {
  const k = (e.key || '').toLowerCase();
  const ctrl = e.ctrlKey || e.metaKey;
  if (ctrl && !e.shiftKey && k === 't') { e.preventDefault(); closeOverlay(); invoke('new_tab', {}).catch(fail); }
  else if (ctrl && k === 'w') { e.preventDefault(); if (S.active) invoke('close_tab', { id: S.active }); }
  else if (ctrl && k === 'l') { e.preventDefault(); focusAddress(); }
  else if (ctrl && (k === 'k' || k === 'e')) { e.preventDefault(); pageSearch(e.shiftKey); }
  else if (ctrl && e.shiftKey && k === 'v' && document.activeElement === document.body) { e.preventDefault(); openClip(); }
  else if (ctrl && !e.shiftKey && k === '\\') { e.preventDefault(); invoke('split_toggle').catch(fail); }
  else if (ctrl && e.shiftKey && k === 'e') { e.preventDefault(); openAi(true); }
  else if (ctrl && e.shiftKey && k === 'd') { e.preventDefault(); openDta(); }
  else if (ctrl && e.shiftKey && k === 's') { e.preventDefault(); quickCapture(); }
  else if (ctrl && k === 'd') { e.preventDefault(); addFavorite(); }
  else if (ctrl && k === 'tab') { e.preventDefault(); invoke('cycle_tab', { delta: e.shiftKey ? -1 : 1 }); }
  else if (e.altKey && /^Digit[1-9]$/.test(e.code || '')) {
    e.preventDefault();
    const f = S.favorites[Number(e.code.slice(5)) - 1];
    if (f) openFav(f.id, false);
  }
  else if (e.key === 'F5' || (ctrl && k === 'r')) { e.preventDefault(); invoke('nav_action', { action: 'reload' }); }
  else if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); invoke('nav_action', { action: 'back' }); }
  else if (e.altKey && e.key === 'ArrowRight') { e.preventDefault(); invoke('nav_action', { action: 'forward' }); }
  else if (e.key === 'Escape' && S.overlay && S.overlay !== 'suggest') {
    e.preventDefault();
    if (S.overlay === 'dialog' && S.dialog) {
      if (S.dialog.type === 'launch') answerLaunch(S.dialog, 'deny'); else answerLogin(S.dialog, 'dismiss');
    } else closeOverlay(true);
  }
});

// ------------------------------------------------------------------ start

async function init() {
  document.querySelectorAll('[data-icon]').forEach((b) => b.prepend(icon(b.dataset.icon)));

  $('#btn-newtab').addEventListener('click', () => { closeOverlay(); invoke('new_tab', {}).catch(fail); });
  $('#btn-back').addEventListener('click', () => invoke('nav_action', { action: 'back' }));
  $('#btn-fwd').addEventListener('click', () => invoke('nav_action', { action: 'forward' }));
  $('#btn-reload').addEventListener('click', () => {
    const t = activeTab();
    invoke('nav_action', { action: t && t.loading ? 'stop' : 'reload' });
  });
  $('#btn-home').addEventListener('click', () => { closeOverlay(); invoke('nav_action', { action: 'home' }).catch(fail); });
  $('#btn-star').addEventListener('click', () => {
    const t = activeTab();
    if (t && S.favorites.some((f) => f.target === liveUrl(t))) openSettings('favorites'); else addFavorite();
  });
  $('#btn-search').addEventListener('click', (e) => (S.overlay === 'search' ? closeOverlay(true) : pageSearch(e.shiftKey)));
  $('#btn-split').addEventListener('click', () => { closeOverlay(); invoke('split_toggle').catch(fail); });
  $('#btn-dta').addEventListener('click', () => (S.overlay === 'dta' ? closeOverlay(true) : openDta()));
  $('#btn-scrap').addEventListener('click', () => (S.overlay === 'scrap' ? closeOverlay(true) : openScrap('library')));
  $('#btn-ai').addEventListener('click', () => (S.overlay === 'ai' ? closeOverlay(true) : openAi(true)));
  document.querySelectorAll('#dta-nav button').forEach((b) => b.addEventListener('click', () => { S.dta.tab = b.dataset.tab; renderDta(); }));
  document.querySelectorAll('#scrap-nav button').forEach((b) => b.addEventListener('click', () => openScrap(b.dataset.tab)));
  document.querySelectorAll('#ai-nav button').forEach((b) => b.addEventListener('click', () => { S.ai.tab = b.dataset.tab; renderAi(); }));
  $('#btn-clip').addEventListener('click', () => (S.overlay === 'clip' ? closeOverlay(true) : openClip()));
  document.querySelectorAll('#clip-nav button').forEach((b) => b.addEventListener('click', () => openClip(b.dataset.tab)));
  $('#btn-menu').addEventListener('click', () => (S.overlay === 'settings' ? closeOverlay(true) : openSettings()));
  document.querySelectorAll('#settings-nav button').forEach((b) => b.addEventListener('click', () => openSettings(b.dataset.tab)));
  document.querySelectorAll('[data-close]').forEach((b) => b.addEventListener('click', () => closeOverlay(true)));
  $('#search-input').addEventListener('input', () => { clearTimeout(searchTimer); searchTimer = setTimeout(runSearch, 80); });
  document.querySelectorAll('#scope-seg button').forEach((b) => b.addEventListener('click', () => {
    if (b.dataset.scope === 'tab' && !S.tabInfo) { toast('This tab is not showing a web page.'); return; }
    S.scope = b.dataset.scope; renderScope(); $('#search-input').focus();
  }));
  wireAddressBar();

  await listen('tabs', (e) => { S.tabs = e.payload.tabs; S.active = e.payload.active; S.split = e.payload.split || null; renderTabs(); });
  await listen('clips', (e) => { S.clips = e.payload; if (S.overlay === 'clip' && S.clipTab === 'clips') renderClip(); });
  await listen('localsend-devices', (e) => { S.devices = e.payload; if (S.overlay === 'clip') renderClip(); });
  await listen('localsend-text', (e) => {
    const { from, text, copied, pasted, bookmarklet } = e.payload;
    const preview = text.replace(/\s+/g, ' ').slice(0, 70);
    if (bookmarklet) {
      toastActions(`📱 Bookmarklet from ${from}`, [
        ['▶ Run on this page', () => runBookmarklet(text)],
        ['★ Save to favourites', () => saveBookmarklet(text)],
      ], 30000);
      return;
    }
    toastActions(`📱 ${from}: ${preview}${pasted ? '  (typed into the page)' : copied ? '  (copied)' : ''}`, [
      pasted ? null : ['Paste into page', () => invoke('use_text', { text, mode: 'insert' }).catch(fail)],
      copied ? null : ['Copy', () => invoke('use_text', { text, mode: 'copy' }).then(() => toast('Copied')).catch(fail)],
      ['Clipboard', () => openClip('clips')],
    ].filter(Boolean), 20000);
  });
  await listen('localsend-files', (e) => {
    const { from, files } = e.payload;
    S.received = [...files.map((f) => ({ ...f, from, at: Date.now() / 1000 })), ...S.received].slice(0, 30);
    if (S.overlay === 'clip' && S.clipTab === 'phone') renderClip();
    const n = files.length;
    const imgs = files.filter((f) => f.image).length;
    const what = imgs === n ? `${n} photo${n > 1 ? 's' : ''}` : `${n} file${n > 1 ? 's' : ''}`;
    toastActions(`📱 ${what} from ${from}`, [
      ['📎 Attach to page', () => invoke('attach_to_page', { paths: files.map((f) => f.path) }).catch(fail)],
      n === 1 ? ['Open', () => invoke('open_path', { path: files[0].path }).catch(fail)] : null,
      ['Show in folder', () => invoke('reveal_path', { path: files[n - 1].path })],
    ].filter(Boolean), 60000);
  });
  await listen('dta-links', (e) => {
    const d = S.dta;
    d.loading = false;
    d.page = { url: e.payload.url, title: e.payload.title || '' };
    d.links = (e.payload.links || []).map((l) => ({ ...l, foundOn: '' }));
    d.sub = safeName(d.page.title || hostOf(d.page.url));
    applyDtaFilters();
    if (S.overlay === 'dta') renderDta();
  });
  await listen('dta-more-links', (e) => {
    const d = S.dta;
    const have = new Set(d.links.map((l) => l.url));
    for (const l of e.payload.links || []) {
      if (!have.has(l.url)) { have.add(l.url); d.links.push({ ...l, foundOn: e.payload.foundOn }); if (matchesDta(l)) d.checked.add(l.url); }
    }
    d.scan = { done: e.payload.done, total: e.payload.total, running: e.payload.done < e.payload.total };
    if (S.overlay === 'dta' && d.tab === 'pick') renderDtaSoon();
  });
  await listen('dta-scan', (e) => { S.dta.scan = { done: e.payload.done, total: e.payload.total, running: false }; if (S.overlay === 'dta') renderDta(); });
  await listen('dta-progress', (e) => {
    S.dta.jobs = e.payload;
    updateDtaBadge();
    if (S.overlay === 'dta' && S.dta.tab === 'queue') renderDtaSoon();
  });
  await listen('scrap-progress', (e) => { S.scrap.busy = e.payload; if (S.overlay === 'scrap') renderScrap(); });
  await listen('scrap-saved', (e) => {
    S.scrap.busy = null;
    S.scrap.items = [...S.scrap.items.filter((i) => i.id !== e.payload.id), e.payload];
    if (S.overlay === 'scrap') { S.scrap.tab = 'library'; renderScrap(); }
    toastActions(`📚 Saved to ScrapBook: ${e.payload.title}`, [['Open', () => invoke('scrap_open', { id: e.payload.id }).catch(fail)]], 10000);
  });
  await listen('ai-source', (e) => {
    const a = S.ai;
    a.source = e.payload.text || '';
    a.sourceKind = e.payload.kind;
    a.editable = !!e.payload.editable;
    if (S.overlay === 'ai') renderAi();
  });
  await listen('ai-chunk', (e) => {
    const a = S.ai;
    const p = e.payload;
    if (p.id === a.chatId) {
      const last = a.chat[a.chat.length - 1];
      if (last && last.role === 'assistant') last.content = p.text;
      if (p.done) { a.busy = false; a.chatId = 0; if (p.error) last.content = (last.content ? last.content + '\n\n' : '') + '⚠ ' + p.error; }
      if (S.overlay === 'ai') renderAiSoon();
      return;
    }
    if (p.id !== a.id) return;
    a.out = p.text + (p.error ? (p.text ? '\n\n' : '') + '⚠ ' + p.error : '');
    if (p.done) a.busy = false;
    if (S.overlay === 'ai') renderAiSoon();
  });
  await listen('ai-status', (e) => { $('#ai-status').textContent = e.payload.message || ''; });
  await listen('hotspot', (e) => { S.hotspot = e.payload; if (S.overlay === 'clip' && S.clipTab === 'phone') renderClip(); });
  await listen('localsend-network', (e) => {
    if (S.ls) S.ls.networks = e.payload;
    if (S.overlay === 'clip' && S.clipTab === 'phone') renderClip();
  });
  await listen('favorites', (e) => { S.favorites = e.payload; renderFavs(); });
  await listen('toast', (e) => toast(e.payload.message, e.payload.path));
  await listen('launch-request', (e) => enqueueDialog({ type: 'launch', ...e.payload }));
  await listen('save-login-offer', (e) => enqueueDialog({ type: 'login', ...e.payload }));
  await listen('ui-action', (e) => {
    const a = e.payload.action;
    if (a === 'focus-address') { closeOverlay(); focusAddress(); }
    else if (a === 'search' || a === 'ferro-search') openSearch();
    else if (a === 'clipboard') openClip();
    else if (a === 'ai') openAi(true);
    else if (a === 'download-all') openDta();
    else if (a === 'scrap-capture') quickCapture();
    else if (a === 'add-favorite') addFavorite();
  });

  try {
    const st = await invoke('get_state');
    S.tabs = st.tabs; S.active = st.active; S.favorites = st.favorites; S.settings = st.settings; S.indexed = st.indexedPages;
    S.split = st.split || null;
  } catch (e) { fail(e); }
  renderTabs();
  renderFavs();
}

init();
