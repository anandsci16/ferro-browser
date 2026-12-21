// Ferro new-tab page: instant search over your favourites, history and local index.
'use strict';

const invoke = window.__TAURI__.core.invoke;
const $ = (q) => document.querySelector(q);

function h(tag, attrs, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === 'class') e.className = v;
    else if (k === 'text') e.textContent = v;
    else if (k === 'html') e.innerHTML = v; // Rust-escaped snippet with <mark>
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v);
  }
  for (const c of kids.flat()) if (c != null && c !== false) e.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return e;
}

const KIND = { url: '🌐', folder: '📁', program: '⚙️', file: '📄' };
let items = [];
let sel = -1;
let seq = 0;

function go(input, newTab) {
  invoke('navigate_input', { input, newTab: !!newTab }).catch((e) => alert(e));
}

function openFav(id, newTab) {
  invoke('open_favorite', { id, newTab: !!newTab }).catch((e) => alert(e));
}

async function suggest(q) {
  const my = ++seq;
  if (!q) { $('#results').replaceChildren(); items = []; return; }
  let res;
  try { res = await invoke('suggest', { query: q }); } catch (e) { return; }
  if (my !== seq) return;
  items = [];
  for (const f of res.favorites) items.push({ fav: f.id, title: `${KIND[f.kind] || '🌐'} ${f.name}`, sub: f.target, badge: 'favourite' });
  const seen = new Set();
  for (const x of res.history) { seen.add(x.url); items.push({ url: x.url, title: x.title || x.url, sub: x.url, badge: 'history' }); }
  for (const x of res.index) if (!seen.has(x.url)) items.push({ url: x.url, title: x.title || x.url, sub: x.url, snip: x.snippet, badge: x.depth ? 'linked page' : null });
  sel = -1;
  render();
}

function render() {
  $('#results').replaceChildren(...items.map((it, i) => h('div', {
    class: 'r' + (i === sel ? ' sel' : ''),
    onclick: (e) => activate(it, e.ctrlKey || e.shiftKey),
  },
  h('div', { class: 'r-title' }, it.title, it.badge ? h('span', { class: 'r-badge', text: it.badge }) : null),
  h('div', { class: 'r-sub', text: it.sub }),
  it.snip ? h('div', { class: 'r-snip', html: it.snip }) : null)));
}

function activate(it, newTab) {
  if (it.fav) openFav(it.fav, newTab);
  else go(it.url, newTab);
}

async function init() {
  const q = $('#q');
  let t = null;
  q.addEventListener('input', () => { clearTimeout(t); t = setTimeout(() => suggest(q.value.trim()), 60); });
  q.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); sel = Math.min(items.length - 1, sel + 1); render(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); sel = Math.max(-1, sel - 1); render(); }
    else if (e.key === 'Enter') {
      e.preventDefault();
      if (sel >= 0 && items[sel]) activate(items[sel], e.altKey);
      else if (q.value.trim()) go(q.value.trim(), e.altKey);
    } else if (e.key === 'Escape') { q.value = ''; suggest(''); }
  });

  try {
    const favs = await invoke('get_favorites');
    const grid = $('#speed');
    if (!favs.length) grid.append(h('p', { class: 'empty', text: 'No favourites yet — press Ctrl+D on a page, or add folders and programs under ⚙ → Favourites.' }));
    favs.forEach((f, i) => grid.append(h('button', {
      class: 'tile', title: f.target,
      onclick: (e) => openFav(f.id, e.ctrlKey || e.shiftKey),
      onauxclick: (e) => { if (e.button === 1) openFav(f.id, true); },
    },
    i < 9 ? h('span', { class: 'n', text: `Alt+${i + 1}` }) : null,
    h('div', { class: 'kind', text: (f.warm ? '⚡' : '') + (KIND[f.kind] || '🌐') }),
    h('div', { class: 'name', text: f.name }),
    h('div', { class: 'target', text: f.target }))));
  } catch (e) { /* ignore */ }

  try {
    const top = await invoke('get_top_sites', { limit: 10 });
    const list = $('#top');
    if (!top.length) $('#top-section').hidden = true;
    for (const s of top) {
      list.append(h('a', { href: s.url }, h('span', { class: 't', text: s.title || s.host }), h('span', { class: 'u', text: s.url })));
    }
  } catch (e) { /* ignore */ }

  try {
    const st = await invoke('index_stats');
    $('#stats').textContent = `${st.pages.toLocaleString()} pages in your local search index · everything stays on this computer`;
  } catch (e) { /* ignore */ }
}

init();
