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
      else if (e.shiftKey && k === 'v') action = 'clipboard';
      else if (e.shiftKey && k === 'e') action = 'ai';
      else if (e.shiftKey && k === 'd') action = 'download-all';
      else if (e.shiftKey && k === 's') action = 'scrap-capture';
      else if (!e.shiftKey && k === '\\') action = 'split';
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
      if (action === 'search' && window.__ferroSearchKey) { window.__ferroSearchKey(); return; }
      invoke('content_shortcut', { action: action, url: null }).catch(function () {});
    }
  }, true);

  // ---------------------------------------------------------------- split view: clicking a pane makes it active
  var lastFocusReport = 0;
  function reportFocus() {
    if (Date.now() - lastFocusReport < 400) return;
    lastFocusReport = Date.now();
    invoke('content_shortcut', { action: 'focus', url: null }).catch(function () {});
  }
  window.addEventListener('focus', reportFocus, true);
  document.addEventListener('pointerdown', reportFocus, true);

  // ---------------------------------------------------------------- clipboard history + shortcut words
  // Hooked into this page and every same-origin frame inside it (VMA mail editors are often frames).
  function isEditable(el) {
    if (!el) return false;
    if (el.isContentEditable) return true;
    if (el.tagName === 'TEXTAREA') return !el.readOnly && !el.disabled;
    if (el.tagName === 'INPUT') return /^(text|search|email|url|tel|)$/i.test(el.type || '') && !el.readOnly && !el.disabled;
    return false;
  }
  // the element that really has the cursor, looking inside same-origin frames
  function deepActive(doc) {
    var el = doc.activeElement;
    for (var i = 0; i < 5 && el && /^(IFRAME|FRAME)$/.test(el.tagName); i++) {
      try { el = el.contentDocument.activeElement; } catch (e) { return null; }
    }
    if (el && el.tagName === 'BODY' && el.isContentEditable) return el;
    return el;
  }
  function selectedText(doc) {
    var el = doc.activeElement;
    if (el && (el.tagName === 'TEXTAREA' || el.tagName === 'INPUT') && typeof el.selectionStart === 'number' &&
        el.selectionEnd > el.selectionStart) {
      return el.value.slice(el.selectionStart, el.selectionEnd);
    }
    var sel = doc.defaultView && doc.defaultView.getSelection();
    return sel ? sel.toString() : '';
  }
  var SC = { list: [], at: 0 };
  function loadShortcuts() {
    if (Date.now() - SC.at < 20000) return;
    SC.at = Date.now();
    invoke('get_shortcuts', {}).then(function (l) { SC.list = l || []; }).catch(function () {});
  }
  function wordBefore(el, doc) {
    if (el.isContentEditable) {
      var sel = doc.defaultView.getSelection();
      if (!sel || !sel.isCollapsed || !sel.anchorNode || sel.anchorNode.nodeType !== 3) return null;
      var m = sel.anchorNode.textContent.slice(0, sel.anchorOffset).match(/(\S+)$/);
      return m ? m[1] : null;
    }
    if (el.selectionStart !== el.selectionEnd) return null;
    var m2 = el.value.slice(0, el.selectionStart).match(/(\S+)$/);
    return m2 ? m2[1] : null;
  }
  function insertText(el, doc, text, eraseBefore) {
    if (el.isContentEditable) {
      var sel = doc.defaultView.getSelection();
      for (var i = 0; i < (eraseBefore || 0); i++) sel.modify('extend', 'backward', 'character');
      // keep line breaks in rich editors
      if (/\n/.test(text) && doc.execCommand('insertHTML', false, text.split('\n').map(function (l) {
        return l.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
      }).join('<br>'))) return true;
      return doc.execCommand('insertText', false, text);
    }
    var end = el.selectionEnd, start = el.selectionStart - (eraseBefore || 0);
    el.setRangeText(text, Math.max(0, start), end, 'end');
    el.dispatchEvent(new Event('input', { bubbles: true }));
    return true;
  }
  function hookDoc(doc) {
    if (!doc || doc.__ferroHooked) return;
    doc.__ferroHooked = true;
    var onCopy = function () {
      var t = selectedText(doc);
      if (t && t.trim() && t.length <= 200000) invoke('clip_add', { text: t }).catch(function () {});
    };
    doc.addEventListener('copy', onCopy, true);
    doc.addEventListener('cut', onCopy, true);
    doc.addEventListener('focusin', function (e) { if (isEditable(e.target)) loadShortcuts(); }, true);
    if (doc.body && doc.body.isContentEditable) loadShortcuts();
    doc.addEventListener('keydown', function (e) {
      if ((e.key !== ' ' && e.key !== 'Tab') || e.ctrlKey || e.altKey || e.metaKey || !SC.list.length) return;
      var el = e.target;
      if (!isEditable(el)) return;
      var word = wordBefore(el, doc);
      if (!word) return;
      var hit = null;
      for (var i = 0; i < SC.list.length && !hit; i++) if (SC.list[i].key === word) hit = SC.list[i];
      for (var j = 0; j < SC.list.length && !hit; j++) if (SC.list[j].key.toLowerCase() === word.toLowerCase()) hit = SC.list[j];
      if (!hit) return;
      e.preventDefault();
      e.stopPropagation();
      insertText(el, doc, hit.text + (e.key === ' ' ? ' ' : ''), word.length);
    }, true);
  }
  function hookFrames() {
    hookDoc(document);
    var frames = document.querySelectorAll('iframe,frame');
    for (var i = 0; i < frames.length && i < 40; i++) {
      try {
        var d = frames[i].contentDocument;
        if (d && d.readyState !== 'uninitialized') hookDoc(d);
      } catch (e) { /* other site: not ours */ }
    }
  }
  hookFrames();
  document.addEventListener('DOMContentLoaded', hookFrames);
  window.addEventListener('load', hookFrames);
  // frames that appear or reload later (mail editors)
  document.addEventListener('focusin', function (e) { if (/^(IFRAME|FRAME)$/.test(e.target.tagName)) hookFrames(); }, true);
  document.addEventListener('load', function (e) { if (e.target && /^(IFRAME|FRAME)$/.test(e.target.tagName)) hookFrames(); }, true);
  document.addEventListener('pointerdown', function () { setTimeout(hookFrames, 0); }, true);
  window.__ferroHookFrames = hookFrames;

  // Ferro's clipboard panel: "Paste into page" types the text where your cursor is.
  window.__ferroInsert = function (text) {
    hookFrames();
    var el = deepActive(document);
    if (!isEditable(el)) return false;
    el.focus();
    return insertText(el, el.ownerDocument, text, 0);
  };

  // ---------------------------------------------------------------- photos / files from the phone
  // Ferro's "Attach to page": put the files into the page's upload box (like choosing them
  // with Browse…), or a picture into the editor you are typing in.
  var lastFileInput = null;
  document.addEventListener('pointerdown', function (e) {
    var t = e.target && e.target.closest ? e.target.closest('input[type=file],label') : null;
    if (t && t.tagName === 'LABEL' && t.control && t.control.type === 'file') t = t.control;
    if (t && t.tagName === 'INPUT') lastFileInput = t;
  }, true);
  function allDocs() {
    var docs = [document];
    var frames = document.querySelectorAll('iframe,frame');
    for (var i = 0; i < frames.length && i < 40; i++) {
      try { if (frames[i].contentDocument) docs.push(frames[i].contentDocument); } catch (e) {}
    }
    return docs;
  }
  function pickFileInput() {
    var act = deepActive(document);
    if (act && act.tagName === 'INPUT' && act.type === 'file' && !act.disabled) return act;
    if (lastFileInput && lastFileInput.isConnected && !lastFileInput.disabled) return lastFileInput;
    var visible = [], hidden = [];
    allDocs().forEach(function (d) {
      Array.prototype.forEach.call(d.querySelectorAll('input[type=file]'), function (inp) {
        if (inp.disabled) return;
        var r = inp.getBoundingClientRect();
        (r.width > 0 && r.height > 0 ? visible : hidden).push(inp);
      });
    });
    return visible[0] || hidden[0] || null;
  }
  window.__ferroAttach = function (list) {
    var files = (list || []).map(function (f) {
      var bin = atob(f.b64), u8 = new Uint8Array(bin.length);
      for (var i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
      return new File([u8], f.name, { type: f.type || 'application/octet-stream', lastModified: Date.now() });
    });
    if (!files.length) return;
    var inp = pickFileInput();
    if (inp) {
      var dt = new DataTransfer();
      if (inp.multiple && inp.files) Array.prototype.forEach.call(inp.files, function (f) { dt.items.add(f); });
      (inp.multiple ? files : files.slice(0, 1)).forEach(function (f) { dt.items.add(f); });
      inp.files = dt.files;
      inp.dispatchEvent(new Event('input', { bubbles: true }));
      inp.dispatchEvent(new Event('change', { bubbles: true }));
      try {
        var box = inp.getBoundingClientRect().width ? inp : (inp.closest('label,form,td,div') || inp);
        box.scrollIntoView({ block: 'center' });
        var old = box.style.outline;
        box.style.outline = '3px solid #2563eb';
        setTimeout(function () { box.style.outline = old; }, 1800);
      } catch (e) {}
      var note = (!inp.multiple && files.length > 1) ? 'attach-one' : 'attach-ok';
      invoke('content_shortcut', { action: note, url: null }).catch(function () {});
      return;
    }
    var ed = deepActive(document);
    var imgs = files.filter(function (f) { return /^image\/(jpeg|png|gif|webp|bmp)$/.test(f.type); });
    if (ed && ed.isContentEditable && imgs.length) {
      var doc = ed.ownerDocument;
      imgs.forEach(function (f) {
        var r = new FileReader();
        r.onload = function () {
          ed.focus();
          doc.execCommand('insertHTML', false, '<img src="' + r.result + '" style="max-width:100%">');
        };
        r.readAsDataURL(f);
      });
      return;
    }
    invoke('content_shortcut', { action: 'attach-none', url: null }).catch(function () {});
  };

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


  // ---------------------------------------------------------------- Download all: links in this page
  window.__ferroDtaCollect = function (nonce) {
    var out = [], seen = {};
    function add(u, text, kind) {
      if (!u || out.length >= 20000) return;
      var a;
      try { a = new URL(u, document.baseURI); } catch (e) { return; }
      if (!/^https?:$/.test(a.protocol)) return;
      a.hash = '';
      var href = a.href;
      if (seen[href]) { if (text && !seen[href].text) seen[href].text = text; return; }
      seen[href] = { url: href, text: (text || '').replace(/\s+/g, ' ').trim().slice(0, 200), kind: kind };
      out.push(seen[href]);
    }
    function scan(doc) {
      Array.prototype.forEach.call(doc.querySelectorAll('a[href], area[href]'), function (a) {
        var img = a.querySelector && a.querySelector('img');
        add(a.getAttribute('href'), a.textContent.trim() || a.title || (img && (img.alt || img.title)) || '', 'link');
      });
      Array.prototype.forEach.call(doc.querySelectorAll('img'), function (i) { add(i.currentSrc || i.src, i.alt || i.title || '', 'image'); });
      Array.prototype.forEach.call(doc.querySelectorAll('video[src], audio[src], source[src], embed[src]'), function (m) { add(m.src || m.getAttribute('src'), '', 'media'); });
      Array.prototype.forEach.call(doc.querySelectorAll('object[data]'), function (m) { add(m.data, '', 'media'); });
      Array.prototype.forEach.call(doc.querySelectorAll('iframe, frame'), function (f) {
        try { if (f.contentDocument && f.contentDocument.documentElement) { scan(f.contentDocument); return; } } catch (e) {}
        add(f.src, '(frame)', 'link');
      });
    }
    try { scan(document); } catch (e) {}
    invoke('dta_page_links', { nonce: nonce, page: { title: document.title, links: out } }).catch(function () {});
  };

  // ---------------------------------------------------------------- ScrapBook capture
  // Serialises the page as you see it (form values, canvas pictures, same-site frames),
  // without scripts; pictures and styles become "ferro-res:N" for Ferro to download.
  window.__ferroScrapCapture = function (nonce, onlySelection) {
    var res = [], resIdx = {}, frames = [];
    function abs(u, base) {
      if (!u) return null;
      try { return new URL(String(u).trim(), base || document.baseURI).href; } catch (e) { return null; }
    }
    function addRes(u) {
      if (!u || !/^https?:/i.test(u)) return null;
      u = u.split('#')[0];
      if (resIdx[u] === undefined) { resIdx[u] = res.length; res.push(u); }
      return 'ferro-res:' + resIdx[u];
    }
    function cssUrls(text, base) {
      return String(text || '').replace(/url\(\s*(['"]?)([^'")]*)\1\s*\)/gi, function (m, q, u) {
        if (!u || /^(data:|#|about:|ferro-res:)/i.test(u.trim())) return m;
        var r = addRes(abs(u, base));
        return r ? 'url("' + r + '")' : m;
      });
    }
    function sheetText(sheet, depth) {
      var out = [];
      try {
        var rules = sheet.cssRules;
        for (var i = 0; i < rules.length; i++) {
          var r = rules[i];
          if (r.type === 3 && r.styleSheet && depth < 5) {
            var inner = sheetText(r.styleSheet, depth + 1);
            if (inner !== null) out.push(r.media && r.media.mediaText ? '@media ' + r.media.mediaText + '{' + inner + '}' : inner);
          } else out.push(cssUrls(r.cssText, sheet.href || document.baseURI));
        }
      } catch (e) { return null; } // a style sheet from another site: keep its link
      return out.join('\n');
    }
    function each(list, fn) { for (var i = 0; i < list.length; i++) fn(list[i], i); }
    function pairs(root, orig, sel, fn) {
      var c = root.querySelectorAll(sel), o = orig ? orig.querySelectorAll(sel) : [];
      for (var i = 0; i < c.length; i++) fn(c[i], c.length === o.length ? o[i] : null);
    }
    function processRoot(root, orig, doc) {
      var base = doc.baseURI;
      // 1. things that need the live original (do these before removing anything)
      pairs(root, orig, 'link', function (l, o) {
        var rel = (l.getAttribute('rel') || '').toLowerCase();
        if (/stylesheet/.test(rel)) {
          var txt = o && o.sheet ? sheetText(o.sheet, 0) : null;
          if (txt !== null && txt !== undefined) {
            var st = doc.createElement('style');
            if (l.getAttribute('media')) st.setAttribute('media', l.getAttribute('media'));
            st.textContent = txt;
            l.replaceWith(st);
          } else {
            var h = abs(l.getAttribute('href'), base);
            if (h) l.setAttribute('href', h);
          }
        } else if (/icon/.test(rel)) {
          var r = addRes(abs(l.getAttribute('href'), base));
          if (r) l.setAttribute('href', r); else l.remove();
        } else l.remove();
      });
      pairs(root, orig, 'img', function (img, o) {
        var src = (o && o.currentSrc) || abs(img.getAttribute('src'), base);
        var lazy = img.getAttribute('data-src') || img.getAttribute('data-original');
        if ((!src || /^data:image\/gif/.test(src)) && lazy) src = abs(lazy, base);
        var r = addRes(src);
        if (r) img.setAttribute('src', r); else if (src && !/^data:/.test(src)) img.setAttribute('src', src);
        img.removeAttribute('srcset'); img.removeAttribute('sizes'); img.removeAttribute('loading');
      });
      pairs(root, orig, 'iframe, frame', function (f, o) {
        var d = null;
        try { d = o && o.contentDocument; } catch (e) { d = null; }
        if (d && d.documentElement && frames.length < 30) {
          var k = frames.length;
          frames.push(null);
          frames[k] = captureDoc(d);
          f.setAttribute('src', 'ferro-frame:' + k);
          f.removeAttribute('srcdoc');
        } else {
          var u = abs(f.getAttribute('src'), base);
          if (u) f.setAttribute('src', u);
        }
      });
      pairs(root, orig, 'input', function (c, o) {
        if (!o) return;
        var t = (o.type || '').toLowerCase();
        if (t === 'checkbox' || t === 'radio') { if (o.checked) c.setAttribute('checked', ''); else c.removeAttribute('checked'); }
        else if (t === 'password') c.removeAttribute('value');
        else if (t !== 'file') c.setAttribute('value', o.value);
      });
      pairs(root, orig, 'textarea', function (c, o) { if (o) c.textContent = o.value; });
      pairs(root, orig, 'select', function (c, o) {
        if (!o) return;
        each(c.options, function (opt, i) { if (o.options[i] && o.options[i].selected) opt.setAttribute('selected', ''); else opt.removeAttribute('selected'); });
      });
      pairs(root, orig, 'canvas', function (c, o) {
        if (!o) return;
        try {
          var img = doc.createElement('img');
          img.src = o.toDataURL();
          img.width = o.width; img.height = o.height;
          if (c.getAttribute('style')) img.setAttribute('style', c.getAttribute('style'));
          if (c.className) img.className = c.className;
          c.replaceWith(img);
        } catch (e) {}
      });
      // 2. other pictures, links and styles
      each(root.querySelectorAll('input[type=image][src], embed[src]'), function (e) { var r = addRes(abs(e.getAttribute('src'), base)); if (r) e.setAttribute('src', r); });
      each(root.querySelectorAll('video[poster]'), function (e) { var r = addRes(abs(e.getAttribute('poster'), base)); if (r) e.setAttribute('poster', r); });
      each(root.querySelectorAll('video[src], audio[src], source[src]'), function (e) { var u = abs(e.getAttribute('src'), base); if (u) e.setAttribute('src', u); });
      each(root.querySelectorAll('[background]'), function (e) { var r = addRes(abs(e.getAttribute('background'), base)); if (r) e.setAttribute('background', r); });
      each(root.querySelectorAll('image[href], image[*|href]'), function (e) {
        var hv = e.getAttribute('href') || e.getAttributeNS('http://www.w3.org/1999/xlink', 'href');
        var r = addRes(abs(hv, base));
        if (r) { e.setAttribute('href', r); e.removeAttributeNS('http://www.w3.org/1999/xlink', 'href'); }
      });
      each(root.querySelectorAll('a[href], area[href]'), function (a) {
        var h = a.getAttribute('href');
        if (/^\s*javascript:/i.test(h)) a.setAttribute('href', '#');
        else if (h && h.charAt(0) !== '#') { var u = abs(h, base); if (u) a.setAttribute('href', u); }
      });
      each(root.querySelectorAll('form[action]'), function (f) { var u = abs(f.getAttribute('action'), base); if (u) f.setAttribute('action', u); });
      each(root.querySelectorAll('style'), function (s) { s.textContent = cssUrls(s.textContent, base); });
      each(root.querySelectorAll('[style]'), function (e) { e.setAttribute('style', cssUrls(e.getAttribute('style'), base)); });
      // 3. remove what doesn't belong in a saved page
      each(root.querySelectorAll('mark[data-vds]'), function (m) { m.replaceWith(doc.createTextNode(m.textContent)); });
      each(root.querySelectorAll('script, base, meta[http-equiv], [data-vds], [data-vds-fav], #vma-ds6-style, .ferro-att, .ferro-att-tmp'), function (n) { n.remove(); });
      each(root.querySelectorAll('[data-vds-hidden]'), function (n) { n.removeAttribute('data-vds-hidden'); });
      each(root.querySelectorAll('*'), function (el) {
        for (var i = el.attributes.length - 1; i >= 0; i--) {
          var n = el.attributes[i].name;
          if (n.length > 2 && n.charAt(0) === 'o' && n.charAt(1) === 'n') el.removeAttribute(n);
        }
      });
    }
    function doctype(d) { return d.doctype ? '<!DOCTYPE ' + d.doctype.name + '>\n' : ''; } // no doctype = old-style page, keep it that way
    function captureDoc(d) {
      var orig = d.documentElement, clone = orig.cloneNode(true);
      processRoot(clone, orig, d);
      return doctype(d) + clone.outerHTML;
    }
    var html, text;
    try {
      var sel = window.getSelection();
      if (onlySelection && sel && !sel.isCollapsed) {
        var head = document.head ? document.head.cloneNode(true) : document.createElement('head');
        var tmp = document.createElement('html');
        processRoot(head, document.head, document);
        var body = document.createElement('body');
        body.setAttribute('style', 'max-width:1100px;margin:24px auto;padding:0 16px');
        for (var i = 0; i < sel.rangeCount; i++) body.appendChild(sel.getRangeAt(i).cloneContents());
        processRoot(body, null, document);
        tmp.appendChild(head); tmp.appendChild(body);
        html = '<!DOCTYPE html>\n' + tmp.outerHTML;
        text = sel.toString();
      } else {
        html = captureDoc(document);
        text = document.body ? document.body.innerText : '';
      }
    } catch (e) {
      html = '<!DOCTYPE html><html><body><p>Ferro could not capture this page: ' + String(e).replace(/</g, '&lt;') + '</p></body></html>';
      text = '';
    }
    var links = [], seenL = {};
    each(document.querySelectorAll('a[href]'), function (a) {
      if (links.length >= 3000) return;
      var h = a.href;
      if (!/^https?:/i.test(h)) return;
      h = h.split('#')[0];
      if (!seenL[h]) { seenL[h] = 1; links.push(h); }
    });
    var iconEl = document.querySelector('link[rel~="icon"]');
    invoke('scrap_page_data', {
      nonce: nonce,
      page: {
        title: document.title, html: html, frames: frames, resources: res,
        text: String(text || '').slice(0, 500000), links: links,
        icon: iconEl ? iconEl.href : (location.origin + '/favicon.ico')
      }
    }).catch(function () {});
  };

  // ---------------------------------------------------------------- AI: the text you are writing
  // Grab the text box you are in (or what you selected) for Ferro's AI, and put the
  // improved text back in the same place.
  window.__ferroAiGrab = function (nonce) {
    var T = { el: null, kind: 'none', start: 0, end: 0, range: null };
    var text = '';
    var el = deepActive(document);
    try {
      if (el && (el.tagName === 'TEXTAREA' || el.tagName === 'INPUT') && isEditable(el)) {
        T.el = el;
        if (el.selectionEnd > el.selectionStart) { T.kind = 'field-sel'; T.start = el.selectionStart; T.end = el.selectionEnd; text = el.value.slice(T.start, T.end); }
        else { T.kind = 'field'; text = el.value; }
      } else if (el && el.isContentEditable) {
        var root = el;
        while (root.parentElement && root.parentElement.isContentEditable) root = root.parentElement;
        var win = root.ownerDocument.defaultView, sel = win.getSelection();
        T.el = root;
        if (sel && !sel.isCollapsed && sel.rangeCount && sel.toString().trim() && root.contains(sel.anchorNode)) { T.kind = 'rich-sel'; T.range = sel.getRangeAt(0).cloneRange(); text = sel.toString(); }
        else { T.kind = 'rich'; text = root.innerText; }
      } else {
        allDocs().some(function (d) {
          var s = d.defaultView && d.defaultView.getSelection();
          if (s && !s.isCollapsed) { T.kind = 'selection'; text = s.toString(); return true; }
          return false;
        });
      }
    } catch (e) {}
    window.__ferroAiTarget = T;
    invoke('ai_source', { nonce: nonce, text: String(text || '').slice(0, 60000), kind: T.kind, editable: T.kind !== 'selection' && T.kind !== 'none' }).catch(function () {});
  };
  window.__ferroAiApply = function (text) {
    var T = window.__ferroAiTarget;
    if (!T || !T.el || !T.el.isConnected) return window.__ferroInsert(text);
    var el = T.el, doc = el.ownerDocument, win = doc.defaultView;
    el.focus();
    if (T.kind === 'field' || T.kind === 'field-sel') {
      var s = T.kind === 'field' ? 0 : T.start, e = T.kind === 'field' ? el.value.length : T.end;
      el.setSelectionRange(s, e);
      if (!doc.execCommand('insertText', false, text)) el.setRangeText(text, s, e, 'end');
      el.dispatchEvent(new Event('input', { bubbles: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
      T.kind = 'field-sel'; T.start = s; T.end = s + text.length;
      return true;
    }
    var sel = win.getSelection();
    var range = T.range;
    if (T.kind === 'rich' || !range) { range = doc.createRange(); range.selectNodeContents(el); }
    sel.removeAllRanges();
    sel.addRange(range);
    insertText(el, doc, text, 0);
    return true;
  };

  if (!isWeb) return; // built-in pages: nothing below applies

  // ---------------------------------------------------------------- VMA Search (built in)
  // Your VMA Search v10.5 bookmarklet, shown automatically on VMA pages (Settings → VMA Search).
  if (trusted) {
    /*__FERRO_VMA__*/
  }
  var vmaAuto = !!(CFG.vmaAuto && hostIn(CFG.vmaHosts, location.hostname));
  window.__ferroNoList = function (auto) {
    if (!auto) invoke('content_shortcut', { action: 'ferro-search', url: null }).catch(function () {});
  };
  // 🔍 / Ctrl+K / Ctrl+E: VMA Search bar if this page has one, else Ferro's own search
  window.__ferroSearchKey = function () {
    if (window.__ferroVmaSearch) {
      try { window.__ferroVmaSearch(false); return; } catch (e) {}
    }
    invoke('content_shortcut', { action: 'ferro-search', url: null }).catch(function () {});
  };
  function startVmaSearch() {
    if (!vmaAuto || !window.__ferroVmaSearch || document.querySelector('input[type=password]')) return;
    try { window.__ferroVmaSearch(true); } catch (e) {}
  }
  window.addEventListener('load', function () { setTimeout(startVmaSearch, 50); });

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
        var root = document.documentElement;
        if (document.querySelector('[data-vds],[data-vds-hidden],[data-vds-fav]')) {
          // VMA Search is filtering this page: save the unfiltered list
          root = root.cloneNode(true);
          Array.prototype.forEach.call(root.querySelectorAll('[data-vds-hidden]'), function (n) { n.removeAttribute('data-vds-hidden'); });
          Array.prototype.forEach.call(root.querySelectorAll('mark[data-vds]'), function (n) { n.replaceWith(n.textContent); });
          Array.prototype.forEach.call(root.querySelectorAll('[data-vds],[data-vds-fav],#vma-ds6-style'), function (n) { n.remove(); });
        }
        var html = dt + root.outerHTML;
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
