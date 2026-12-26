// Anand Browser — the tab strip and address bar.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (s) => document.querySelector(s);
let tabs = [], active = null, editing = false, marks = [], auto = false;

const current = () => tabs.find((t) => t.id === active);
const shown = (u) => (!u || u === 'about:blank' ? '' : u);
function name(t) {
  if (t.title) return t.title;
  if (!t.url || t.url === 'about:blank') return 'New tab';
  try { return new URL(t.url).hostname || t.url; } catch (e) { return t.url; }
}
function favicon(t) {
  try {
    const u = new URL(t.url);
    if (!/^https?:$/.test(u.protocol)) return null;
    return u.origin + '/favicon.ico';
  } catch (e) { return null; }
}

function render() {
  const box = $('#tabs');
  box.replaceChildren(...tabs.map((t) => {
    const el = document.createElement('div');
    el.className = 'tab' + (t.id === active ? ' on' : '');
    el.title = name(t) + (shown(t.url) ? '\n' + t.url : '');
    let icon;
    if (t.loading) { icon = document.createElement('span'); icon.className = 'spin'; }
    else if (favicon(t)) { icon = document.createElement('img'); icon.src = favicon(t); icon.onerror = () => { const d = document.createElement('span'); d.className = 'dot'; icon.replaceWith(d); }; }
    else { icon = document.createElement('span'); icon.className = 'dot'; }
    const label = document.createElement('span');
    label.className = 't';
    label.textContent = name(t);
    const x = document.createElement('button');
    x.className = 'x'; x.textContent = '×'; x.title = 'Close (Ctrl+W)';
    x.onclick = (e) => { e.stopPropagation(); invoke('close_tab', { id: t.id }); };
    el.append(icon, label, x);
    el.onmousedown = (e) => { if (e.button === 0 && e.target !== x) invoke('activate_tab', { id: t.id }); };
    el.onauxclick = (e) => { if (e.button === 1) invoke('close_tab', { id: t.id }); };
    return el;
  }));
  const t = current();
  if (!editing) $('#addr').value = t ? shown(t.url) : '';
  const on = !!(t && marks.some((m) => m.url === t.url));
  $('#star').classList.toggle('on', on);
  $('#star').innerHTML = on ? '&#x2605;' : '&#x2606;';
  $('#star').title = on ? 'Remove bookmark (Ctrl+D)' : 'Bookmark this page (Ctrl+D)';
  $('#reload').innerHTML = t && t.loading ? '&#x2715;' : '&#x21bb;';
  $('#reload').title = t && t.loading ? 'Stop' : 'Reload (F5)';
}

function favOf(url) {
  try { const u = new URL(url); return /^https?:$/.test(u.protocol) ? u.origin + '/favicon.ico' : null; } catch (e) { return null; }
}
function renderMarks() {
  const list = $('#list');
  if (!marks.length) {
    const h = document.createElement('span');
    h.className = 'hint';
    h.textContent = '☆ bookmarks the page here  ·  Closing keeps Anand running in the background — Ctrl+Alt+A brings it back';
    list.replaceChildren(h);
  } else {
    list.replaceChildren(...marks.map((m, i) => {
      const el = document.createElement('button');
      el.className = 'mark';
      el.title = m.title + '\n' + m.url + '\nRight-click: rename or delete';
      const f = favOf(m.url);
      let icon;
      if (f) { icon = document.createElement('img'); icon.src = f; icon.onerror = () => { const d = document.createElement('span'); d.className = 'dot'; icon.replaceWith(d); }; }
      else { icon = document.createElement('span'); icon.className = 'dot'; }
      const t = document.createElement('span');
      t.textContent = m.title || m.url;
      el.append(icon, t);
      el.onclick = (e) => invoke('open_bookmark', { url: m.url, newTab: e.ctrlKey || e.metaKey });
      el.onauxclick = (e) => { if (e.button === 1) invoke('open_bookmark', { url: m.url, newTab: true }); };
      el.oncontextmenu = (e) => {
        e.preventDefault();
        const name = prompt('Rename the bookmark (leave empty to delete it):', m.title || '');
        if (name === null) return;
        const next = marks.slice();
        if (name.trim()) next[i] = { ...m, title: name.trim() }; else next.splice(i, 1);
        invoke('save_bookmarks', { bookmarks: next });
      };
      return el;
    }));
  }
  $('#auto').classList.toggle('on', auto);
  $('#auto').title = auto ? 'Starts with Windows (hidden, Ctrl+Alt+A opens it) — click to turn off' : 'Start with Windows (hidden, Ctrl+Alt+A opens it) — click to turn on';
}
listen('bookmarks', (e) => { marks = e.payload; renderMarks(); render(); });
$('#star').onclick = () => invoke('toggle_bookmark');
$('#auto').onclick = () => invoke('set_autostart', { on: !auto }).then((v) => { auto = v; renderMarks(); });

listen('tabs', (e) => { tabs = e.payload.tabs; active = e.payload.active; render(); });
listen('focus-address', () => { const a = $('#addr'); a.focus(); a.select(); });

$('#add').onclick = () => invoke('new_tab', { url: null });
$('#back').onclick = () => invoke('nav', { action: 'back' });
$('#fwd').onclick = () => invoke('nav', { action: 'forward' });
$('#reload').onclick = () => { const t = current(); invoke('nav', { action: t && t.loading ? 'stop' : 'reload' }); };
$('#home').onclick = () => invoke('nav', { action: 'home' });
$('#home').oncontextmenu = (e) => {
  e.preventDefault();
  const t = current();
  const url = t ? shown(t.url) : '';
  invoke('set_home', { url });
  $('#home').title = url ? 'Home: ' + url : 'Home: blank page';
};

const addr = $('#addr');
// clicking into the address bar selects all of it (like other browsers)
let justFocused = false;
addr.addEventListener('focus', () => { editing = true; addr.select(); justFocused = true; });
addr.addEventListener('mouseup', (e) => { if (justFocused) { e.preventDefault(); justFocused = false; } });
addr.addEventListener('blur', () => { editing = false; render(); });
addr.addEventListener('keydown', (e) => {
  if (e.key === 'Enter') {
    const v = addr.value.trim();
    if (!v) return;
    editing = false;
    if (e.altKey) invoke('new_tab', { url: v }); else invoke('navigate', { input: v });
    addr.blur();
  } else if (e.key === 'Escape') {
    editing = false; render(); addr.blur();
  }
});

// keyboard shortcuts while the bar has focus (pages forward theirs themselves)
document.addEventListener('keydown', (e) => {
  const k = e.key.toLowerCase();
  const ctrl = e.ctrlKey || e.metaKey;
  let done = true;
  if (ctrl && k === 't') e.shiftKey ? invoke('reopen_tab') : invoke('new_tab', { url: null });
  else if (ctrl && k === 'w') invoke('close_tab', { id: null });
  else if (ctrl && k === 'l') { addr.focus(); addr.select(); }
  else if (ctrl && k === 'd') invoke('toggle_bookmark');
  else if (ctrl && k === 'tab') invoke('cycle_tab', { step: e.shiftKey ? -1 : 1 });
  else if (k === 'f5' || (ctrl && k === 'r')) invoke('nav', { action: 'reload' });
  else if (e.altKey && k === 'arrowleft') invoke('nav', { action: 'back' });
  else if (e.altKey && k === 'arrowright') invoke('nav', { action: 'forward' });
  else done = false;
  if (done) e.preventDefault();
});

invoke('get_tabs').then((s) => {
  tabs = s.tabs; active = s.active; marks = s.bookmarks || []; auto = !!s.autostart;
  render(); renderMarks();
  $('#home').title = s.home ? 'Home: ' + s.home + ' — right-click: make this page the home page' : 'Home — right-click: make this page the home page';
});
