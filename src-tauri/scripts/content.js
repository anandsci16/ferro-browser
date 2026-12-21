// Ferro content script: injected into every tab before the page's own scripts.
// It talks to Rust only through the few commands granted in capabilities/content-remote.json,
// and Rust re-checks everything against the tab's real URL.
(function () {
  'use strict';
  if (window.top !== window) return;
  if (window.__ferroContent) return;
  window.__ferroContent = true;

  var CFG = __FERRO_CONFIG__;

  function invoke(cmd, args) {
    try {
      var t = window.__TAURI_INTERNALS__;
      if (!t || !t.invoke) return Promise.reject('no ipc');
      return t.invoke(cmd, args || {});
    } catch (e) {
      return Promise.reject(e);
    }
  }

  var isWeb = /^https?:$/.test(location.protocol) &&
    !/^(tauri|rbdoc|ipc)\.localhost$/i.test(location.hostname);

  function globToRe(p) {
    return new RegExp('^' + String(p).trim().replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*') + '$', 'i');
  }
  function hostIn(list, host) {
    return (list || []).some(function (p) { return p && globToRe(p).test(host); });
  }
  var trusted = isWeb && hostIn(CFG.trusted, location.hostname);

  // ---------------------------------------------------------------- shortcuts
  // Keys pressed inside a page never reach the browser UI, so forward the browser-level ones.
  window.addEventListener('keydown', function (e) {
    var k = (e.key || '').toLowerCase();
    var action = null;
    if (e.ctrlKey && !e.altKey && !e.metaKey) {
      if (e.shiftKey && k === 'tab') action = 'prev-tab';
      else if (!e.shiftKey) {
        if (k === 't') action = 'new-tab';
        else if (k === 'w') action = 'close-tab';
        else if (k === 'l') action = 'focus-address';
        else if (k === 'e') action = 'search';
        else if (k === 'd') action = 'add-favorite';
        else if (k === 'tab') action = 'next-tab';
      }
    } else if (e.altKey && !e.ctrlKey && !e.shiftKey && /^Digit[1-9]$/.test(e.code || '')) {
      action = 'fav-' + e.code.slice(5);
    }
    if (action) {
      e.preventDefault();
      e.stopPropagation();
      invoke('content_shortcut', { action: action, url: null }).catch(function () {});
    }
  }, true);

  // ---------------------------------------------------------------- links
  function isPathLink(h) {
    return /^file:/i.test(h) || /^\\\\[^\\]/.test(h) || /^[a-zA-Z]:[\\/]/.test(h);
  }

  function anchorFrom(e) {
    var n = e.target;
    return n && n.closest ? n.closest('a[href]') : null;
  }

  function handleLink(e, middle) {
    var a = anchorFrom(e);
    if (!a) return;
    var raw = (a.getAttribute('href') || '').trim();
    // file://, \\server\share, C:\... -> Explorer / program launcher / document viewer
    if (isPathLink(raw)) {
      e.preventDefault();
      e.stopPropagation();
      invoke('request_open_path', { target: raw }).catch(function () {});
      return;
    }
    // Ctrl+click / middle-click / target=_blank -> a Ferro tab instead of a pop-up window
    var href = a.href;
    if (!/^https?:/i.test(href)) return;
    var bg = middle || e.ctrlKey || e.metaKey;
    var blank = (a.getAttribute('target') || '').toLowerCase() === '_blank';
    if (bg || blank) {
      e.preventDefault();
      e.stopPropagation();
      invoke('content_shortcut', { action: bg ? 'open-tab-bg' : 'open-tab', url: href }).catch(function () {});
    }
  }
  document.addEventListener('click', function (e) { if (e.button === 0) handleLink(e, false); }, true);
  document.addEventListener('auxclick', function (e) { if (e.button === 1) handleLink(e, true); }, true);

  // ---------------------------------------------------------------- tab title / favicon / SPA navigation
  var lastMeta = '';
  function favicon() {
    var l = document.querySelector('link[rel~="icon"]') || document.querySelector('link[rel="shortcut icon"]');
    try {
      if (l && l.getAttribute('href')) return new URL(l.getAttribute('href'), location.href).href;
    } catch (e) {}
    return isWeb ? location.origin + '/favicon.ico' : null;
  }
  function reportMeta() {
    var m = { title: document.title || '', favicon: favicon() };
    var s = JSON.stringify(m) + location.href;
    if (s === lastMeta) return;
    lastMeta = s;
    invoke('tab_meta', { meta: m }).catch(function () {});
  }
  setInterval(reportMeta, 1500);
  document.addEventListener('DOMContentLoaded', reportMeta);
  window.addEventListener('load', reportMeta);

  ['pushState', 'replaceState'].forEach(function (fn) {
    var orig = history[fn];
    history[fn] = function () {
      var r = orig.apply(this, arguments);
      setTimeout(onSpaNavigate, 0);
      return r;
    };
  });
  window.addEventListener('popstate', function () { setTimeout(onSpaNavigate, 0); });
  var spaTimer = null;
  function onSpaNavigate() {
    reportMeta();
    clearTimeout(spaTimer);
    spaTimer = setTimeout(scheduleIndex, 2500);
  }

  if (!isWeb) return; // built-in pages: nothing below applies

  // ---------------------------------------------------------------- instant navigation
  // Chromium speculation rules: prefetch same-site links on hover; on trusted intranet
  // hosts, fully pre-render them so the click shows the page instantly.
  function addSpeculationRules() {
    if (!CFG.prefetch) return;
    if (!(window.HTMLScriptElement && HTMLScriptElement.supports && HTMLScriptElement.supports('speculationrules'))) return;
    var skip = (CFG.skip || []).filter(Boolean).map(function (p) { return { href_matches: '*' + p + '*' }; });
    var where = skip.length
      ? { and: [{ href_matches: '/*' }, { not: { or: skip } }] }
      : { href_matches: '/*' };
    var rules = { prefetch: [{ where: where, eagerness: 'moderate' }] };
    if (trusted && CFG.prerenderTrusted) rules.prerender = [{ where: where, eagerness: 'moderate' }];
    var s = document.createElement('script');
    s.type = 'speculationrules';
    s.textContent = JSON.stringify(rules);
    (document.head || document.documentElement).appendChild(s);
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', addSpeculationRules);
  else addSpeculationRules();

  // ---------------------------------------------------------------- indexing
  function idle(fn, timeout) {
    if (window.requestIdleCallback) requestIdleCallback(fn, { timeout: timeout || 3000 });
    else setTimeout(fn, 200);
  }

  var indexedUrl = null;
  function scheduleIndex() {
    if (!CFG.indexing || hostIn(CFG.indexExclude, location.hostname)) return;
    if (document.visibilityState === 'prerender') return;
    var here = location.href.split('#')[0];
    if (indexedUrl === here) return;
    indexedUrl = here;
    idle(indexPage, 4000);
  }

  function collectLinks() {
    var out = [];
    var seen = {};
    var here = location.href.split('#')[0];
    var anchors = document.querySelectorAll('a[href]');
    for (var i = 0; i < anchors.length && out.length < 500; i++) {
      var u;
      try { u = new URL(anchors[i].getAttribute('href'), location.href); } catch (e) { continue; }
      if (!/^https?:$/.test(u.protocol)) continue;
      u.hash = '';
      var s = u.href;
      if (s === here || seen[s]) continue;
      seen[s] = 1;
      out.push({ url: s, text: (anchors[i].innerText || anchors[i].title || '').trim().slice(0, 200) });
    }
    return out;
  }

  function indexPage() {
    var text = document.body ? (document.body.innerText || '') : '';
    var page = {
      url: location.href,
      title: document.title || '',
      text: text.slice(0, CFG.maxTextChars || 400000),
      links: collectLinks()
    };
    invoke('ingest_page', { page: page }).then(function (plan) {
      if (plan && plan.fetch && plan.fetch.length) crawl(plan.fetch);
    }).catch(function () {});
  }

  function blobToBase64(blob) {
    return new Promise(function (resolve, reject) {
      var r = new FileReader();
      r.onload = function () { var s = String(r.result); resolve(s.slice(s.indexOf(',') + 1)); };
      r.onerror = reject;
      r.readAsDataURL(blob);
    });
  }

  // Same-site links one level down are fetched *here*, inside the page, so your
  // cookies and Windows sign-in apply. Rust only receives the content.
  function crawl(urls) {
    var parent = location.href;
    var i = 0;
    function next() {
      if (i >= urls.length) return Promise.resolve();
      var u = urls[i++];
      var ctl = window.AbortController ? new AbortController() : null;
      var timer = ctl ? setTimeout(function () { ctl.abort(); }, 15000) : null;
      return fetch(u, { credentials: 'include', redirect: 'follow', signal: ctl ? ctl.signal : undefined })
        .then(function (r) {
          clearTimeout(timer);
          if (!r.ok) return;
          var ct = (r.headers.get('content-type') || '').toLowerCase();
          var len = +(r.headers.get('content-length') || 0);
          var finalUrl = r.url || u;
          if (/text\/html|xhtml|text\/plain/.test(ct)) {
            return r.text().then(function (html) {
              return invoke('ingest_child', { child: {
                parent: parent, url: finalUrl, contentType: ct, html: html.slice(0, 3000000), dataB64: null } });
            });
          }
          if (CFG.indexDocs && /pdf|officedocument|msword|ms-excel|opendocument|csv/.test(ct) &&
              (!len || len <= CFG.maxDocBytes)) {
            return r.blob().then(function (b) {
              if (b.size > CFG.maxDocBytes) return;
              return blobToBase64(b).then(function (b64) {
                return invoke('ingest_child', { child: {
                  parent: parent, url: finalUrl, contentType: ct, html: null, dataB64: b64 } });
              });
            });
          }
        })
        .catch(function () {})
        .then(function () { return new Promise(function (res) { idle(res, 1500); }); })
        .then(next);
    }
    // 3 parallel workers, at idle priority so the page you are reading stays smooth
    next(); next(); next();
  }

  window.addEventListener('load', function () { setTimeout(scheduleIndex, 1200); });
  document.addEventListener('visibilitychange', function () {
    if (document.visibilityState === 'visible') scheduleIndex();
  });

  // ---------------------------------------------------------------- offer to save logins
  if (CFG.offerSaveLogins && !hostIn(CFG.neverSave, location.hostname)) {
    var offered = 0;
    var capture = function (root) {
      var scope = (root && root.querySelector) ? root : document;
      var pw = scope.querySelector('input[type=password]');
      if (!pw || !pw.value || Date.now() - offered < 3000) return;
      var form = pw.form || document;
      var user = null;
      var cands = form.querySelectorAll('input[type=email],input[type=text],input[type=tel],input:not([type])');
      for (var j = 0; j < cands.length; j++) {
        if (cands[j].compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING) user = cands[j];
      }
      offered = Date.now();
      invoke('offer_save_login', { offer: { username: user ? user.value : '', password: pw.value } }).catch(function () {});
    };
    document.addEventListener('submit', function (e) { capture(e.target); }, true);
    document.addEventListener('click', function (e) {
      var b = e.target && e.target.closest ? e.target.closest('button,input[type=submit],[role=button]') : null;
      if (b) capture(b.form || document);
    }, true);
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Enter' && e.target && e.target.type === 'password') capture(e.target.form || document);
    }, true);
  }
})();
