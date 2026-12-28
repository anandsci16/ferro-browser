// Fire TV style controls for any website: move between tiles, play, seek, next video.
(function () {
  if (window.tvKey) return;
  var box = document.createElement('div');
  box.style.cssText = 'position:fixed;display:none;border:5px solid #f90;border-radius:8px;pointer-events:none;z-index:2147483647;box-sizing:border-box';
  var current = null, filled = null;

  function visible(e) {
    var r = e.getBoundingClientRect(), s = getComputedStyle(e);
    return r.width > 20 && r.height > 14 && s.visibility !== 'hidden' && s.display !== 'none';
  }
  function items() {
    return [].filter.call(document.querySelectorAll('a[href],button,input,select,textarea,[role=button],[onclick]'), visible);
  }
  function show(e) {
    current = e;
    if (!box.isConnected) document.documentElement.appendChild(box);
    e.scrollIntoView({ block: 'center', inline: 'nearest' });
    var r = e.getBoundingClientRect();
    box.style.display = 'block';
    box.style.left = r.left + 'px'; box.style.top = r.top + 'px';
    box.style.width = r.width + 'px'; box.style.height = r.height + 'px';
  }
  function move(dir) {
    var list = items();
    if (!current || !current.isConnected) {
      var first = list.filter(function (e) { var r = e.getBoundingClientRect(); return r.bottom > 0 && r.top < innerHeight; });
      var tile = first.filter(function (e) { return e.querySelector('img'); })[0] || first[0];
      if (tile) show(tile);
      return;
    }
    var a = current.getBoundingClientRect(), best = null, score = 1e9;
    var ax = a.left + a.width / 2, ay = a.top + a.height / 2;
    list.forEach(function (e) {
      if (e === current) return;
      var b = e.getBoundingClientRect(), dx = b.left + b.width / 2 - ax, dy = b.top + b.height / 2 - ay;
      var ahead = dir === 'left' ? -dx : dir === 'right' ? dx : dir === 'up' ? -dy : dy;
      if (ahead < 8) return;
      var side = dir === 'left' || dir === 'right' ? Math.abs(dy) : Math.abs(dx);
      var s = ahead + side * 3;
      if (s < score) { score = s; best = e; }
    });
    if (best) show(best);
    else if (dir === 'up' || dir === 'down') { scrollBy(0, dir === 'up' ? -400 : 400); current = null; box.style.display = 'none'; }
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

  window.tvKey = function (k) {
    if (filled && !filled.v.isConnected) unfill();
    var v = filled && filled.v;
    if (k === 'next') return next();
    if (k === 'playpause') { v = v || video(); if (v) v.paused ? v.play() : v.pause(); return !!v; }
    if (k === 'rewind' || k === 'forward') { v = v || video(); if (v) v.currentTime += k === 'forward' ? 10 : -10; return !!v; }
    if (v) {
      if (k === 'left' || k === 'right') v.currentTime += k === 'right' ? 10 : -10;
      else if (k === 'ok') v.paused ? v.play() : v.pause();
      else if (k === 'down') next();
      else if (k === 'up' || k === 'back') unfill();
      return true;
    }
    if (k === 'back') return false;
    if (k === 'ok') {
      var big = video();
      if (current && current.isConnected) {
        if (current.matches('input,textarea,select')) current.focus();
        else { try { if (current.querySelector('img')) sessionStorage.tvAutoplay = '1'; } catch (e) {} current.click(); }
      } else if (big) fill(big);
      return true;
    }
    move(k);
    return true;
  };

  // After choosing a tile, make the new page's video fill the screen.
  function auto() {
    var tries = 0;
    var t = setInterval(function () {
      var wanted = false;
      try { wanted = sessionStorage.tvAutoplay === '1'; } catch (e) {}
      var v = video();
      if (wanted && v && v.clientWidth > 300) { try { delete sessionStorage.tvAutoplay; } catch (e) {} fill(v); }
      if (!wanted || v || ++tries > 20) clearInterval(t);
    }, 500);
  }
  auto();
})();
