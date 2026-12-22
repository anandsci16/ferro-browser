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
  // Same rule as util.rs is_intranet_host: trusted list, single-label names, private IPs, internal suffixes
  function isIntranet(host) {
    host = String(host || '').toLowerCase();
    if (!host) return false;
    if (hostIn(CFG.trusted, host)) return true;
    var m = host.match(/^(\d+)\.(\d+)\.(\d+)\.(\d+)$/);
    if (m) {
      var a = +m[1], b = +m[2];
      return a === 10 || a === 127 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 169 && b === 254);
    }
    if (host.indexOf('.') < 0) return true;
    return /\.(local|lan|corp|internal|intranet|localdomain|home\.arpa)$/.test(host);
  }
  var trusted = isWeb && isIntranet(location.hostname);

  function idle(fn, timeout) {
    if (window.requestIdleCallback) requestIdleCallback(fn, { timeout: timeout || 3000 });
    else setTimeout(fn, 200);
  }
  function onReady(fn) {
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', fn);
    else fn();
  }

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
    if (e.target && e.target.closest && e.target.closest('.ferro-att')) return; // our buttons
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
    if ((bg || blank) && !a.hasAttribute('download')) {
      e.preventDefault();
      e.stopPropagation();
      invoke('content_shortcut', { action: bg ? 'open-tab-bg' : 'open-tab', url: href }).catch(function () {});
    }
  }
  document.addEventListener('click', function (e) { if (e.button === 0) handleLink(e, false); }, true);
  document.addEventListener('auxclick', function (e) { if (e.button === 1) handleLink(e, true); }, true);

  // ---------------------------------------------------------------- tab title / favicon / load time
  var lastMeta = '';
  var loadMsSent = false;
  function favicon() {
    var l = document.querySelector('link[rel~="icon"]') || document.querySelector('link[rel="shortcut icon"]');
    try {
      if (l && l.getAttribute('href')) return new URL(l.getAttribute('href'), location.href).href;
    } catch (e) {}
    return isWeb ? location.origin + '/favicon.ico' : null;
  }
  function loadMs() {
    try {
      var n = performance.getEntriesByType('navigation')[0];
      return n && n.loadEventEnd > 0 ? n.loadEventEnd : null;
    } catch (e) { return null; }
  }
  function reportMeta() {
    var m = { title: document.title || '', favicon: favicon(), loadMs: null, nodes: null,
      scrollY: Math.round(window.scrollY || 0) };
    var s = JSON.stringify(m) + location.href;
    var lm = loadMsSent ? null : loadMs();
    if (s === lastMeta && lm === null) return;
    lastMeta = s;
    if (lm !== null) {
      m.loadMs = lm;
      m.nodes = document.getElementsByTagName('*').length;
      loadMsSent = true;
    }
    invoke('tab_meta', { meta: m }).catch(function () {});
  }
  setInterval(reportMeta, 1500);
  document.addEventListener('DOMContentLoaded', reportMeta);
  window.addEventListener('load', function () { setTimeout(reportMeta, 50); });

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
    spaTimer = setTimeout(function () { scheduleIndex(false); }, 2500);
  }

  if (!isWeb) return; // built-in pages: nothing below applies

  // ---------------------------------------------------------------- attachment buttons
  // Every link to a file gets small  View · Save · Open  buttons:
  //   View = built-in viewer, Save = Downloads folder, Open = Downloads + its Windows app.
  var FILE_RE = /\.(pdf|docx?|docm|dotx|xlsx|xlsm|xlsb|xls|csv|tsv|pptx?|ppsx|odt|ods|odp|rtf|txt|zip|7z|rar|msg|eml|jpe?g|png|gif|bmp|tiff?|dwg|dxf|mp4|xml)(?=$|[\s)\]?#&,;:'"])/i;
  var VIEWABLE = /^(pdf|docx|docm|dotx|xlsx|xlsm|xlsb|xls|ods|csv|tsv|doc|rtf|odt|ppt|pptx|odp)$/;
  var MAX_DECORATE = 3000;
  var decorated = 0;

  // a file name in link text: "...rev02 - 21dec2026.xlsx (application/...)"
  var TEXT_FILE_RE = new RegExp('[\\w\\-)\\]]' + FILE_RE.source, 'i');

  function fileExt(a) {
    var u;
    try { u = new URL(a.href); } catch (e) { return null; }
    var path = u.pathname;
    try { path = decodeURIComponent(path); } catch (e) {}
    var m = path.match(FILE_RE) ||
      (a.getAttribute('download') || '').match(FILE_RE) ||
      (a.textContent || '').slice(0, 400).match(TEXT_FILE_RE);
    if (m) return m[1].toLowerCase();
    if (/attach/i.test(path) || a.hasAttribute('download')) return 'file'; // e.g. /mail/attachment?id=5
    return null;
  }

  function startDownload(href, intent) {
    invoke('download_intent', { url: href, intent: intent }).then(function () {
      var t = document.createElement('a');
      t.href = href;
      t.setAttribute('download', '');
      t.className = 'ferro-att-tmp';
      t.style.display = 'none';
      (document.body || document.documentElement).appendChild(t);
      t.click();
      setTimeout(function () { t.remove(); }, 1000);
    }).catch(function () {});
  }

  function button(label, title, intent, href) {
    var b = document.createElement('button');
    b.type = 'button';
    b.textContent = label;
    b.title = title;
    b.addEventListener('click', function (e) {
      e.preventDefault();
      e.stopPropagation();
      startDownload(href, intent);
    }, true);
    return b;
  }

  function decorate(a) {
    if (decorated >= MAX_DECORATE || a.__ferroAtt || a.classList.contains('ferro-att-tmp')) return;
    a.__ferroAtt = true;
    if (!/^https?:/i.test(a.href)) return;
    var ext = fileExt(a);
    if (!ext) return;
    decorated++;
    var box = document.createElement('span');
    box.className = 'ferro-att';
    if (VIEWABLE.test(ext) || ext === 'file') box.appendChild(button('View', 'Show it inside Ferro', 'view', a.href));
    box.appendChild(button('Save', 'Save to your Downloads folder', 'save', a.href));
    box.appendChild(button('Open', 'Save and open it in its Windows app (Excel, Word, …)', 'open', a.href));
    a.insertAdjacentElement('afterend', box);
  }

  function addAttachmentStyle() {
    if (document.getElementById('ferro-att-style')) return;
    var st = document.createElement('style');
    st.id = 'ferro-att-style';
    st.textContent =
      '.ferro-att{display:inline-flex;gap:3px;margin:0 4px;vertical-align:middle;white-space:nowrap}' +
      '.ferro-att button{all:unset;font:11px/16px "Segoe UI",Arial,sans-serif;padding:0 6px;border:1px solid #b9c4d8;' +
      'border-radius:8px;background:#f3f6fb;color:#1d4ed8;cursor:pointer}' +
      '.ferro-att button:hover{background:#dbe6ff}';
    (document.head || document.documentElement).appendChild(st);
  }

  function scanLinks(root) {
    var list = (root.querySelectorAll ? root : document).querySelectorAll('a[href]');
    if (root.matches && root.matches('a[href]')) decorate(root);
    for (var i = 0; i < list.length && decorated < MAX_DECORATE; i++) decorate(list[i]);
  }

  onReady(function () {
    addAttachmentStyle();
    idle(function () { scanLinks(document); }, 1500);
    var pending = [];
    var timer = null;
    new MutationObserver(function (muts) {
      for (var i = 0; i < muts.length; i++) {
        for (var j = 0; j < muts[i].addedNodes.length; j++) {
          var n = muts[i].addedNodes[j];
          if (n.nodeType === 1 && !(n.classList && n.classList.contains('ferro-att'))) pending.push(n);
        }
      }
      if (pending.length && !timer) {
        timer = setTimeout(function () {
          var nodes = pending; pending = []; timer = null;
          nodes.forEach(function (n) { if (n.isConnected) scanLinks(n); });
        }, 400);
      }
    }).observe(document.documentElement, { childList: true, subtree: true });
  });

  // ---------------------------------------------------------------- instant navigation
  // Prefetch same-site links on hover (pre-render on intranet hosts). Skipped on huge
  // pages: evaluating the rules over thousands of links costs more than it saves.
  function addSpeculationRules() {
    if (!CFG.prefetch) return;
    if (!(window.HTMLScriptElement && HTMLScriptElement.supports && HTMLScriptElement.supports('speculationrules'))) return;
    if (document.links.length > 2500) return;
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
  window.addEventListener('load', function () { idle(addSpeculationRules, 2000); });

  // ---------------------------------------------------------------- indexing
  var indexedUrl = null;
  function scheduleIndex(force) {
    if (!CFG.indexing || hostIn(CFG.indexExclude, location.hostname)) return;
    if (document.visibilityState === 'prerender') return;
    var here = location.href.split('#')[0];
    if (!force && indexedUrl === here) return;
    indexedUrl = here;
    idle(function () { indexPage(force); }, 4000);
  }

  function collectLinks(max) {
    var out = [];
    var seen = {};
    var here = location.href.split('#')[0];
    var anchors = document.links;
    for (var i = 0; i < anchors.length && out.length < max; i++) {
      var href = anchors[i].href;
      if (!/^https?:/i.test(href)) continue;
      var s = href.split('#')[0];
      if (s === here || seen[s]) continue;
      seen[s] = 1;
      out.push({ url: s, text: '' });
    }
    return out;
  }

  function indexPage(force) {
    var text = document.body ? (document.body.innerText || '') : '';
    var page = {
      url: location.href,
      title: document.title || '',
      text: text.slice(0, CFG.maxTextChars || 400000),
      links: collectLinks(force ? 20000 : 600),
      force: !!force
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

  // Read at most `max` bytes of a response; null if it is bigger.
  function readCapped(resp, max) {
    if (!resp.body || !resp.body.getReader) return resp.arrayBuffer().then(function (b) { return b.byteLength > max ? null : b; });
    var reader = resp.body.getReader();
    var chunks = [];
    var total = 0;
    function pump() {
      return reader.read().then(function (r) {
        if (r.done) {
          var out = new Uint8Array(total);
          var off = 0;
          chunks.forEach(function (c) { out.set(c, off); off += c.length; });
          return out.buffer;
        }
        total += r.value.length;
        if (total > max) { reader.cancel(); return null; }
        chunks.push(r.value);
        return pump();
      });
    }
    return pump();
  }

  function charsetOf(ct) {
    var m = /charset=([^;]+)/i.exec(ct || '');
    try { return new TextDecoder(m ? m[1].trim() : 'utf-8'); } catch (e) { return new TextDecoder('utf-8'); }
  }

  // Linked pages (same site) are fetched *here*, inside the page, so your cookies and
  // Windows sign-in apply. ONE request at a time with a pause in between, and it stops
  // as soon as the server gets slow — a busy intranet server is never flooded.
  var crawling = false;
  function crawl(urls) {
    if (crawling) return;
    crawling = true;
    var parent = location.href;
    var i = 0;
    var MAX_HTML = 4 * 1024 * 1024;
    function done() { crawling = false; }
    function next() {
      if (i >= urls.length) return done();
      var u = urls[i++];
      var started = Date.now();
      var ctl = window.AbortController ? new AbortController() : null;
      var timer = ctl ? setTimeout(function () { ctl.abort(); }, 20000) : null;
      fetch(u, { credentials: 'include', redirect: 'follow', signal: ctl ? ctl.signal : undefined })
        .then(function (r) {
          if (!r.ok) return;
          var ct = (r.headers.get('content-type') || '').toLowerCase();
          var len = +(r.headers.get('content-length') || 0);
          var finalUrl = r.url || u;
          if (/text\/html|xhtml|text\/plain/.test(ct)) {
            if (len > MAX_HTML) return;
            return readCapped(r, MAX_HTML).then(function (buf) {
              if (!buf) return;
              return invoke('ingest_child', { child: {
                parent: parent, url: finalUrl, contentType: ct,
                html: charsetOf(ct).decode(buf), dataB64: null } });
            });
          }
          if (CFG.indexDocs && /pdf|officedocument|msword|ms-excel|opendocument|csv/.test(ct) &&
              (!len || len <= CFG.maxDocBytes)) {
            return readCapped(r, CFG.maxDocBytes).then(function (buf) {
              if (!buf) return;
              return blobToBase64(new Blob([buf])).then(function (b64) {
                return invoke('ingest_child', { child: {
                  parent: parent, url: finalUrl, contentType: ct, html: null, dataB64: b64 } });
              });
            });
          }
        })
        .catch(function () {})
        .then(function () {
          clearTimeout(timer);
          var took = Date.now() - started;
          if (took > 8000) return done(); // server is busy: stop, continue next time
          setTimeout(function () { idle(next, 2000); }, Math.min(2000, 250 + took));
        });
    }
    next();
  }

  // Called by the browser's "Index linked pages" button for this tab.
  window.__ferroCrawl = function () {
    if (crawling) return 'busy';
    scheduleIndex(true);
    return 'started';
  };

  window.addEventListener('load', function () { setTimeout(function () { scheduleIndex(false); }, 1200); });
  document.addEventListener('visibilitychange', function () {
    if (document.visibilityState === 'visible') scheduleIndex(false);
  });

  // ---------------------------------------------------------------- saved copy of slow pages
  // A slow intranet page (e.g. a big report) is saved after it loads, so next time
  // Ferro can show it instantly while the live page loads in the background.
  function maybeSnapshot() {
    if (!CFG.snapshots || !trusted) return;
    var lm = loadMs();
    if (!lm || lm < (CFG.snapMinMs || 1500)) return;
    if (document.querySelector('input[type=password]')) return; // never save login pages
    invoke('snapshot_check', {}).then(function (ok) {
      if (!ok) return;
      idle(function () {
        var dt = '';
        try { if (document.doctype) dt = new XMLSerializer().serializeToString(document.doctype); } catch (e) {}
        var html = dt + document.documentElement.outerHTML;
        if (html.length > 60000000) return;
        invoke('save_snapshot', { title: document.title || '', html: html }).catch(function () {});
      }, 5000);
    }).catch(function () {});
  }
  window.addEventListener('load', function () { setTimeout(maybeSnapshot, 3000); });

  // ---------------------------------------------------------------- offer to save logins
  if (CFG.offerSaveLogins && !hostIn(CFG.neverSave, location.hostname)) {
    var offered = 0;
    var capture = function (root) {
      var scope = (root && root.querySelector) ? root : document;
      var pw = scope.querySelector('input[type=password]') || document.querySelector('input[type=password]');
      if (!pw || !pw.value || Date.now() - offered < 3000) return;
      var form = pw.form || document;
      var user = null;
      var cands = form.querySelectorAll('input[type=email],input[type=text],input[type=tel],input[type=number],input:not([type])');
      for (var j = 0; j < cands.length; j++) {
        if (cands[j].compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING) user = cands[j];
      }
      offered = Date.now();
      invoke('offer_save_login', { offer: { username: user ? user.value : '', password: pw.value } }).catch(function () {});
    };
    document.addEventListener('submit', function (e) { capture(e.target); }, true);
    document.addEventListener('click', function (e) {
      var b = e.target && e.target.closest ? e.target.closest('button,input[type=submit],input[type=button],input[type=image],[role=button],a') : null;
      if (b) capture(b.form || document);
    }, true);
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Enter' && e.target && e.target.type === 'password') capture(e.target.form || document);
    }, true);
  }
})();
