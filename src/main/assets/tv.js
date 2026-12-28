// Fire TV style controls for any website: move between tiles, play, seek, next video.
(function () {
  if (window.tvKey) return;
  var box = document.createElement('div');
  box.style.cssText = 'position:fixed;display:none;border:5px solid #f90;border-radius:8px;pointer-events:none;transition:all .1s;z-index:2147483647;box-sizing:border-box';
  var current = null, filled = null, left = false; // left: viewer chose to leave full screen

  function visible(e) {
    var r = e.getBoundingClientRect(), s = getComputedStyle(e);
    return r.width > 20 && r.height > 14 && s.visibility !== 'hidden' && s.display !== 'none' && s.opacity !== '0';
  }
  function reachable(e) {
    var r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
    if (x < 0 || x > innerWidth) return false;
    if (y < 0 || y > innerHeight) return true;
    var t = document.elementFromPoint(x, y);
    return !t || t === e || e.contains(t) || t.contains(e) || t === box;
  }
  function items() {
    return [].filter.call(document.querySelectorAll('a[href],button,input,select,textarea,summary,[role=button],[onclick]'), function (e) { return visible(e) && reachable(e); });
  }
  function show(e) {
    current = e;
    if (!box.isConnected) document.documentElement.appendChild(box);
    var q = e.getBoundingClientRect();
    if (q.top < 0 || q.bottom > innerHeight) e.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' });
    box.style.display = 'block';
    place();
  }
  function place() { // keeps the outline on its item while pages and pop-ups move
    if (!current || !current.isConnected || box.style.display === 'none') return;
    var r = current.getBoundingClientRect();
    box.style.left = r.left + 'px'; box.style.top = r.top + 'px';
    box.style.width = r.width + 'px'; box.style.height = r.height + 'px';
  }
  function move(dir) {
    var list = items();
    if (!current || !current.isConnected) {
      var first = list.filter(function (e) { var r = e.getBoundingClientRect(); return r.bottom > 0 && r.top < innerHeight; });
      var tile = first.filter(function (e) { return e.querySelector('img'); })[0] || first[0];
      if (tile) show(tile); else return edge(dir);
      return;
    }
    var a = current.getBoundingClientRect(), best = null, score = 1e9;
    var ax = a.left + a.width / 2, ay = a.top + a.height / 2;
    list.forEach(function (e) {
      if (e === current) return;
      var b = e.getBoundingClientRect(), dx = b.left + b.width / 2 - ax, dy = b.top + b.height / 2 - ay;
      var ahead = dir === 'left' ? -dx : dir === 'right' ? dx : dir === 'up' ? -dy : dy;
      if (ahead < 8) return;
      // gap between edges sideways, so a narrow box under a wide button is not skipped
      var flat = dir === 'left' || dir === 'right';
      var gap = flat ? Math.max(0, Math.max(a.top, b.top) - Math.min(a.bottom, b.bottom))
                     : Math.max(0, Math.max(a.left, b.left) - Math.min(a.right, b.right));
      var s = ahead + gap * 3 + Math.abs(flat ? dy : dx) * 0.1;
      if (s < score) { score = s; best = e; }
    });
    // Never leap more than most of a screen: scroll instead, so nothing is skipped.
    var b = best && best.getBoundingClientRect();
    if (b && b.top < innerHeight * 1.6 && b.bottom > -innerHeight * 0.6) show(best); else return edge(dir);
  }
  function edge(dir) {
    if (dir !== 'up' && dir !== 'down') return;
    var pane = null; // a pop-up with its own scrollbar scrolls before the page does
    for (var e = document.elementFromPoint(innerWidth / 2, innerHeight / 2); e && e !== document.body && e !== document.documentElement; e = e.parentElement)
      if (e.scrollHeight > e.clientHeight + 10 && /auto|scroll/.test(getComputedStyle(e).overflowY)) { pane = e; break; }
    if (dir === 'up' && (pane ? pane.scrollTop : scrollY) <= 0) { current = null; box.style.display = 'none'; return 'top'; }
    (pane || window).scrollBy({ top: (dir === 'up' ? -0.6 : 0.6) * innerHeight, behavior: 'instant' }); current = null; box.style.display = 'none';
  }
  function video() {
    return [].filter.call(document.querySelectorAll('video'), visible)
      .sort(function (a, b) { return b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight; })[0];
  }
  function fill(v) {
    var saved = [];
    function set(e, css) { saved.push([e, e.getAttribute('style')]); e.style.cssText += css; }
    for (var p = v.parentElement; p; p = p.parentElement) set(p, ';transform:none!important;filter:none!important;contain:none!important;z-index:2147483646!important;overflow:visible!important');
    set(v, ';position:fixed!important;left:0!important;top:0!important;width:100vw!important;height:100vh!important;max-width:none!important;max-height:none!important;z-index:2147483646!important;background:#000!important;object-fit:contain!important');
    box.style.display = 'none';
    filled = { v: v, saved: saved };
    v.play();
  }
  function unfill() {
    filled.saved.forEach(function (s) { s[1] === null ? s[0].removeAttribute('style') : s[0].setAttribute('style', s[1]); });
    filled = null;
  }
  function next() {
    var here = location.href.split('#')[0];
    var link = [].filter.call(document.querySelectorAll('a[href]'), function (a) {
      return a.querySelector('img') && visible(a) && a.href.split('#')[0] !== here && a.host === location.host;
    })[0];
    if (!link) return false;
    try { sessionStorage.tvAutoplay = '1'; } catch (e) {}
    link.click();
    return true;
  }

  // ---- Netflix-style view: the site's videos as big tiles ----
  var grid = null, tiles = [], picked = 0, COLS = 4;
  function store(k, v) { try { if (v === undefined) return sessionStorage[k]; if (v === null) delete sessionStorage[k]; else sessionStorage[k] = v; } catch (e) {} }
  function playlist() { try { return JSON.parse(store('tvList') || '[]'); } catch (e) { return []; } }

  function collect() {
    var seen = {}, out = [], here = location.href.split('#')[0];
    [].forEach.call(document.querySelectorAll('a[href]'), function (a) {
      var img = a.querySelector('img');
      if (!img || a.host !== location.host) return;
      var url = a.href.split('#')[0], d = img.dataset;
      var src = d.src || d.thumb_url || d.thumbUrl || d.mediumthumb || d.original || img.currentSrc || img.src;
      var r = img.getBoundingClientRect();
      if (url === here || seen[url] || !src || src.indexOf('data:') === 0 || r.width < 100 || r.height < 60) return;
      var title = (img.alt || a.title || a.textContent || '').trim();
      if (!title) { var t = a.parentElement && a.parentElement.parentElement && a.parentElement.parentElement.querySelector('a[title]'); title = t ? t.title : ''; }
      seen[url] = 1;
      out.push({ url: url, img: new URL(src, location.href).href, title: title.slice(0, 90) });
    });
    return out;
  }
  function popupOpen() { // age check or cookie box: leave the site's own page showing
    for (var e = document.elementFromPoint(innerWidth / 2, innerHeight / 2); e && e !== document.body && e !== document.documentElement; e = e.parentElement) {
      var r = e.getBoundingClientRect();
      if (getComputedStyle(e).position === 'fixed' && r.width > innerWidth * 0.3 && r.height > innerHeight * 0.25) return true;
    }
    return false;
  }
  function el(tag, css, text) { var e = document.createElement(tag); e.style.cssText = css; if (text) e.textContent = text; return e; }
  function openGrid() {
    var list = collect();
    if (list.length < 6 || popupOpen()) return false;
    var more = document.querySelector('a[rel=next],link[rel=next],.page_next a,a.next-page,a.next');
    if (more && more.href) list.push({ url: more.href, img: '', title: 'More videos \u25B6', more: true });
    grid = el('div', 'position:fixed;left:0;top:0;width:100vw;height:100vh;overflow:hidden auto;background:#141414;z-index:2147483640;padding:1.5vw;box-sizing:border-box;scroll-behavior:smooth');
    var wrap = el('div', 'display:grid;grid-template-columns:repeat(' + COLS + ',1fr);gap:1.4vw;padding-bottom:20vh');
    tiles = list.map(function (item) {
      var t = el('div', 'border:0.4vw solid transparent;border-radius:0.8vw;background:#222;overflow:hidden;cursor:pointer;transition:transform .12s');
      if (item.img) {
        var i = el('img', 'display:block;width:100%;aspect-ratio:16/9;object-fit:cover');
        i.loading = 'lazy'; i.src = item.img; t.appendChild(i);
      }
      t.appendChild(el('div', 'color:#fff;font:1.5vw/1.3 sans-serif;text-align:left;padding:0.6vw;height:' + (item.img ? '2.6em' : '10vw') + ';overflow:hidden', item.title));
      t.item = item;
      t.onclick = function () { play(tiles.indexOf(t)); };
      wrap.appendChild(t);
      return t;
    });
    grid.appendChild(wrap);
    document.documentElement.appendChild(grid);
    box.style.display = 'none';
    [].forEach.call(document.querySelectorAll('video,audio'), function (v) { v.pause(); });
    pick(store('tvPage') === location.href ? +store('tvIndex') || 0 : 0);
    return true;
  }
  function closeGrid() { grid.remove(); grid = null; tiles = []; }
  function pick(i) {
    if (tiles[picked]) tiles[picked].style.cssText += ';border-color:transparent;transform:none';
    picked = Math.max(0, Math.min(tiles.length - 1, i));
    var t = tiles[picked];
    t.style.cssText += ';border-color:#fff;transform:scale(1.06)';
    t.scrollIntoView({ block: 'center' });
  }
  function play(i) {
    var item = tiles[i].item;
    if (item.more) { location.href = item.url; return; }
    store('tvList', JSON.stringify(tiles.filter(function (t) { return !t.item.more; }).map(function (t) { return t.item.url; })));
    store('tvIndex', i); store('tvPage', location.href); store('tvAutoplay', '1');
    location.href = item.url;
  }
  function step(by) { // next or previous video from the tiles
    var list = playlist(), i = list.indexOf(location.href.split('#')[0]);
    if (i < 0) i = +store('tvIndex') || 0;
    if (!list[i + by]) return false;
    store('tvIndex', i + by); store('tvAutoplay', '1');
    location.replace(list[i + by]); // Back still returns to the tiles
    return true;
  }
  function gridKey(k) {
    if (k === 'left') pick(picked - 1);
    else if (k === 'right') pick(picked + 1);
    else if (k === 'down') pick(picked + COLS);
    else if (k === 'up') { if (picked < COLS) return 'top'; pick(picked - COLS); }
    else if (k === 'ok' || k === 'playpause' || k === 'next') play(picked);
    else if (k === 'view' || k === 'full') closeGrid();
    else if (k === 'back') return false;
    return true;
  }

  window.tvKey = function (k) {
    if (grid) return gridKey(k);
    if (k === 'view') return openGrid();
    if (filled && !filled.v.isConnected) unfill();
    var v = (filled && filled.v) || (document.fullscreenElement && video());
    if (k === 'full') { left = !!filled; if (filled) unfill(); else if (video()) fill(video()); else return false; return true; }
    if (k === 'next') return step(1) || next();
    if (k === 'playpause') { v = v || video(); if (v) v.paused ? v.play() : v.pause(); return !!v; }
    if (k === 'rewind' || k === 'forward') { v = v || video(); if (v) v.currentTime += k === 'forward' ? 10 : -10; return !!v; }
    if (v) {
      if (k === 'left' || k === 'right') v.currentTime += k === 'right' ? 10 : -10;
      else if (k === 'ok') v.paused ? v.play() : v.pause();
      else if (k === 'down') step(1) || next();
      else if (k === 'up') step(-1);
      else if (k === 'back') { left = true; if (filled) unfill(); if (playlist().length) history.back(); else if (document.fullscreenElement) document.exitFullscreen(); }
      return true;
    }
    if (k === 'back') return false;
    if (k === 'ok') {
      var big = video();
      if (current && current.isConnected) {
        if (current.matches('input[type=email],input[name*=mail]')) { current.focus(); return 'email'; }
        if (current.matches('textarea,input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit])')) { current.focus(); return 'type'; }
        else if (current.matches('select')) current.focus();
        else { try { if (current.querySelector('img')) sessionStorage.tvAutoplay = '1'; } catch (e) {} current.click(); }
      } else if (big) fill(big);
      return true;
    }
    return move(k) || true;
  };

  window.tvType = function (text) {
    var e = document.activeElement;
    if (!e || !('value' in e)) return;
    var d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), 'value');
    d && d.set ? d.set.call(e, text) : (e.value = text);
    e.dispatchEvent(new Event('input', { bubbles: true }));
    if (e.form && e.form.requestSubmit) e.form.requestSubmit();
  };

  // Video pages: put the player full screen once any pop-up is gone. List pages: show the tiles.
  function watchPage() {
    return store('tvAutoplay') === '1' || !!document.querySelector('meta[property="og:type"][content^=video]') ||
      /\/(video|watch|view_video)[^\/]*[\/.?]/i.test(location.pathname + location.search);
  }
  function auto() {
    var tries = 0;
    setInterval(function () {
      place();
      if (++tries % 5 || filled || grid) return;
      var v = video();
      if (watchPage() || (v && v.clientWidth > innerWidth * 0.4)) {
        if (!left && v && v.clientWidth > 200 && !popupOpen()) { store('tvAutoplay', null); box.style.display = 'none'; fill(v); }
      } else if (tries <= 80) { if (openGrid()) tries = 80; }
    }, 100);
  }
  if (!document.querySelector('meta[name=viewport]') && document.head) {
    var m = document.createElement('meta'); m.name = 'viewport'; m.content = 'width=device-width,initial-scale=1'; document.head.appendChild(m);
  }
  if (location.protocol !== 'file:') auto();
})();
