// Injected by Ferro (Rust: autologin.rs) only after the tab's real URL matched a saved login.
(function (L) {
  'use strict';
  if (!L || !L.password) return;
  var KEY = 'ferro-autologin-' + L.id;

  function visible(el) {
    return !!(el && (el.offsetWidth || el.offsetHeight || el.getClientRects().length));
  }

  // Works with React/Vue/Angular inputs: use the native setter, then fire events.
  function setValue(el, v) {
    try {
      var proto = Object.getPrototypeOf(el);
      var desc = Object.getOwnPropertyDescriptor(proto, 'value');
      if (desc && desc.set) desc.set.call(el, v); else el.value = v;
    } catch (e) { el.value = v; }
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }

  function q(sel) { try { return sel ? document.querySelector(sel) : null; } catch (e) { return null; } }

  function findPassword() {
    if (L.passwordSelector) return q(L.passwordSelector);
    var all = document.querySelectorAll('input[type=password]');
    for (var i = 0; i < all.length; i++) if (visible(all[i])) return all[i];
    return null;
  }

  function findUser(pw) {
    if (L.usernameSelector) return q(L.usernameSelector);
    var scope = (pw && pw.form) || document;
    var c = Array.prototype.filter.call(
      scope.querySelectorAll('input[type=email],input[type=text],input[type=tel],input[type=number],input:not([type])'),
      visible);
    if (pw) {
      // the last text field before the password field
      c = c.filter(function (x) { return x.compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING; });
      if (c.length) return c[c.length - 1];
      return null;
    }
    var named = c.filter(function (x) {
      return /user|login|email|account|uid|name|ident/i.test((x.name || '') + ' ' + (x.id || '') + ' ' + (x.autocomplete || ''));
    });
    return named[0] || null;
  }

  function submit(pw) {
    var btn = L.submitSelector ? q(L.submitSelector) : null;
    var form = pw && pw.form;
    if (!btn && form) btn = form.querySelector('button[type=submit],input[type=submit],button:not([type])');
    if (!btn) {
      btn = Array.prototype.find.call(document.querySelectorAll('button,input[type=submit],[role=button]'), function (b) {
        return visible(b) && /log ?in|sign ?in|submit|continue|anmelden|connexion|entrar/i.test(b.innerText || b.value || '');
      });
    }
    if (btn) btn.click();
    else if (form) { if (form.requestSubmit) form.requestSubmit(); else form.submit(); }
  }

  var tries = 0;
  var timer = setInterval(function () {
    tries++;
    var pw = findPassword();
    var user = findUser(pw);
    if (user && L.username && !user.value) setValue(user, L.username);
    if (pw && !pw.value) setValue(pw, L.password);
    if (pw && pw.value) {
      clearInterval(timer);
      if (L.autoSubmit) {
        var last = +(sessionStorage.getItem(KEY) || 0);
        if (Date.now() - last > 60000) {
          try { sessionStorage.setItem(KEY, String(Date.now())); } catch (e) {}
          setTimeout(function () { submit(pw); }, 300);
        }
      }
    } else if (tries > 50) {
      clearInterval(timer); // ~10 s, covers slow single-page-app login screens
    }
  }, 200);
})(__FERRO_LOGIN__);
