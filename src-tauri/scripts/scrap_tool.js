// Ferro ScrapBook toolbar, shown on pages saved in the ScrapBook:
// highlighter (4 colours), sticky notes, remove parts of the page, undo, save.
(function () {
  'use strict';
  if (window.__ferroScrapTool) return;
  window.__ferroScrapTool = true;
  var meta = document.querySelector('meta[name="ferro-scrap"]');
  if (!meta) return;
  var TOKEN = meta.getAttribute('content');
  var SAVE_URL = meta.getAttribute('data-save');
  var ORIGINAL = meta.getAttribute('data-url');
  var COLORS = { yellow: '#fff176', green: '#b9f6ca', pink: '#ffcdd2', blue: '#b3e5fc' };
  var dirty = false, mode = '', undo = [];

  function start() {
    var host = document.createElement('div');
    host.id = 'ferro-scrap-toolbar';
    host.setAttribute('data-ferro-ui', '1');
    host.style.cssText = 'position:fixed;top:10px;right:10px;z-index:2147483647;all:initial;position:fixed;top:10px;right:10px;z-index:2147483647';
    var root = host.attachShadow({ mode: 'open' });
    root.innerHTML =
      '<style>' +
      '.bar{font:13px "Segoe UI",system-ui,sans-serif;display:flex;gap:4px;align-items:center;background:#fff;color:#222;border:1px solid #ccd;border-radius:10px;padding:5px 7px;box-shadow:0 4px 18px rgba(0,0,0,.18)}' +
      'button{font:inherit;border:1px solid #d6d9e0;background:#f7f8fa;border-radius:7px;padding:3px 8px;cursor:pointer;color:#222}' +
      'button:hover{background:#e8eefc;border-color:#7aa0f0}button.on{background:#dbe7ff;border-color:#2563eb}' +
      '.dot{width:18px;height:18px;padding:0;border-radius:50%}' +
      '.sep{width:1px;height:18px;background:#dde;margin:0 3px}.save{background:#2563eb;color:#fff;border-color:#2563eb}' +
      '.save[disabled]{opacity:.45;cursor:default}.msg{color:#666;margin-left:4px;white-space:nowrap}.min{padding:2px 6px}' +
      '</style>' +
      '<div class="bar" id="bar">' +
      '<span title="ScrapBook">📚</span>' +
      '<button class="dot" data-c="yellow" title="Highlight the selected text (yellow)" style="background:#fff176"></button>' +
      '<button class="dot" data-c="green" title="Highlight (green)" style="background:#b9f6ca"></button>' +
      '<button class="dot" data-c="pink" title="Highlight (pink)" style="background:#ffcdd2"></button>' +
      '<button class="dot" data-c="blue" title="Highlight (blue)" style="background:#b3e5fc"></button>' +
      '<button id="erase" title="Click a highlight to remove it">⌫ Highlight</button>' +
      '<span class="sep"></span>' +
      '<button id="note" title="Click on the page to place a sticky note">🗒 Note</button>' +
      '<button id="remove" title="Click parts of the page to delete them">✂ Remove</button>' +
      '<button id="undo" title="Undo">↶</button>' +
      '<span class="sep"></span>' +
      '<button id="save" class="save" disabled title="Save changes (Ctrl+S)">Save</button>' +
      (ORIGINAL ? '<button id="orig" title="Open the original page">Original ↗</button>' : '') +
      '<span class="msg" id="msg"></span>' +
      '<button id="hide" class="min" title="Hide toolbar">×</button>' +
      '</div>';
    document.documentElement.appendChild(host);
    var $ = function (id) { return root.getElementById(id); };
    var msg = function (t) { $('msg').textContent = t || ''; };
    var setDirty = function (d) { dirty = d; $('save').disabled = !d; if (d) msg('not saved'); };
    var setMode = function (m) {
      mode = mode === m ? '' : m;
      ['erase', 'note', 'remove'].forEach(function (b) { $(b).classList.toggle('on', mode === b); });
      document.documentElement.style.cursor = mode === 'note' ? 'copy' : mode ? 'crosshair' : '';
      msg(mode === 'note' ? 'click where the note goes' : mode === 'remove' ? 'click a part to delete it' : mode === 'erase' ? 'click a highlight' : '');
    };

    // ---------------- highlighter
    Array.prototype.forEach.call(root.querySelectorAll('.dot'), function (b) {
      b.addEventListener('mousedown', function (e) { e.preventDefault(); }); // keep the selection
      b.addEventListener('click', function () { highlight(COLORS[b.getAttribute('data-c')]); });
    });
    function textNodesIn(range) {
      var out = [];
      var walker = document.createTreeWalker(range.commonAncestorContainer.nodeType === 1 ? range.commonAncestorContainer : range.commonAncestorContainer.parentNode, NodeFilter.SHOW_TEXT);
      var n;
      while ((n = walker.nextNode())) if (range.intersectsNode(n) && n.nodeValue.trim()) out.push(n);
      return out;
    }
    function highlight(color) {
      var sel = window.getSelection();
      if (!sel || sel.isCollapsed) { msg('select some text first'); return; }
      var range = sel.getRangeAt(0);
      var marks = [];
      textNodesIn(range).forEach(function (node) {
        var s = node === range.startContainer ? range.startOffset : 0;
        var e = node === range.endContainer ? range.endOffset : node.nodeValue.length;
        if (e <= s) return;
        var part = node;
        if (s > 0) part = part.splitText(s);
        if (e - s < part.nodeValue.length) part.splitText(e - s);
        var mark = document.createElement('mark');
        mark.className = 'ferro-hl';
        mark.style.cssText = 'background:' + color + ';color:inherit;padding:0;border-radius:2px';
        part.parentNode.insertBefore(mark, part);
        mark.appendChild(part);
        marks.push(mark);
      });
      sel.removeAllRanges();
      if (marks.length) {
        undo.push(function () { marks.forEach(unwrap); });
        setDirty(true);
      }
    }
    function unwrap(m) {
      if (!m.parentNode) return;
      while (m.firstChild) m.parentNode.insertBefore(m.firstChild, m);
      m.parentNode.removeChild(m);
    }

    // ---------------- sticky notes
    function makeNote(x, y, text) {
      var n = document.createElement('div');
      n.className = 'ferro-sticky';
      n.style.cssText = 'position:absolute;left:' + x + 'px;top:' + y + 'px;width:220px;min-height:70px;z-index:2147483000;' +
        'background:#fff9c4;border:1px solid #e6d36b;border-radius:6px;box-shadow:0 3px 10px rgba(0,0,0,.18);' +
        'font:13px "Segoe UI",sans-serif;color:#333;padding:8px 10px;white-space:pre-wrap';
      n.setAttribute('contenteditable', 'true');
      n.textContent = text || '';
      n.addEventListener('input', function () { setDirty(true); });
      document.body.appendChild(n);
      return n;
    }

    // ---------------- clicks on the page
    var outlined = null;
    document.addEventListener('mouseover', function (e) {
      if (mode !== 'remove' || host.contains(e.target)) return;
      if (outlined) outlined.style.outline = outlined.__ferroOutline || '';
      outlined = e.target;
      outlined.__ferroOutline = outlined.style.outline;
      outlined.style.outline = '2px dashed #e11d48';
    }, true);
    document.addEventListener('click', function (e) {
      if (!mode || e.composedPath().indexOf(host) >= 0) return;
      e.preventDefault();
      e.stopPropagation();
      if (mode === 'note') {
        var n = makeNote(e.pageX, e.pageY, '');
        n.focus();
        undo.push(function () { n.remove(); });
        setDirty(true);
        setMode('note');
      } else if (mode === 'remove') {
        var t = e.target;
        if (t === document.body || t === document.documentElement) return;
        t.style.outline = t.__ferroOutline || '';
        var parent = t.parentNode, next = t.nextSibling;
        parent.removeChild(t);
        undo.push(function () { parent.insertBefore(t, next); });
        setDirty(true);
      } else if (mode === 'erase') {
        var m = e.target.closest && e.target.closest('mark.ferro-hl');
        if (m) {
          var p = m.parentNode, nx = m.nextSibling, kids = Array.prototype.slice.call(m.childNodes);
          unwrap(m);
          undo.push(function () { p.insertBefore(m, nx && nx.parentNode === p ? nx : null); kids.forEach(function (k) { m.appendChild(k); }); });
          setDirty(true);
        }
      }
    }, true);
    // links in saved pages open normally unless a tool is on
    $('note').addEventListener('click', function () { setMode('note'); });
    $('remove').addEventListener('click', function () { setMode('remove'); if (mode !== 'remove' && outlined) outlined.style.outline = outlined.__ferroOutline || ''; });
    $('erase').addEventListener('click', function () { setMode('erase'); });
    $('undo').addEventListener('click', function () { var f = undo.pop(); if (f) { f(); setDirty(true); } });
    $('hide').addEventListener('click', function () { host.remove(); });
    if ($('orig')) $('orig').addEventListener('click', function () { window.open(ORIGINAL, '_blank'); });

    // ---------------- save
    function save() {
      if (!dirty) return;
      if (outlined) outlined.style.outline = outlined.__ferroOutline || '';
      setMode('');
      var clone = document.documentElement.cloneNode(true);
      var tb = clone.querySelector('#ferro-scrap-toolbar');
      if (tb) tb.remove();
      Array.prototype.forEach.call(clone.querySelectorAll('meta[name="ferro-scrap"], script[src*="_ferro/"]'), function (n) { n.remove(); });
      Array.prototype.forEach.call(clone.querySelectorAll('[contenteditable].ferro-sticky'), function (n) { n.removeAttribute('contenteditable'); n.setAttribute('data-sticky', '1'); });
      var html = (document.doctype ? '<!DOCTYPE ' + document.doctype.name + '>\n' : '') + clone.outerHTML;
      msg('saving…');
      fetch(SAVE_URL, { method: 'POST', headers: { 'x-ferro-token': TOKEN, 'content-type': 'text/plain;charset=utf-8' }, body: html })
        .then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); setDirty(false); msg('saved ✓'); })
        .catch(function (e) { msg('not saved: ' + e.message); });
    }
    $('save').addEventListener('click', save);
    document.addEventListener('keydown', function (e) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save(); }
      if (e.key === 'Escape' && mode) setMode(mode);
    }, true);
    window.addEventListener('beforeunload', function (e) { if (dirty) { e.preventDefault(); e.returnValue = ''; } });
    // notes saved earlier can be edited again
    Array.prototype.forEach.call(document.querySelectorAll('.ferro-sticky[data-sticky]'), function (n) {
      n.setAttribute('contenteditable', 'true');
      n.addEventListener('input', function () { setDirty(true); });
    });
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start);
  else start();
})();
