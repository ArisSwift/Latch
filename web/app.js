(function () {
  var counter = 0;
  var pending = {};

  function latchEscapeHtml(value) {
    return String(value == null ? '' : value)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function parsePayload(payload) {
    if (payload == null) return null;
    if (typeof payload !== 'string') return payload;
    var trimmed = payload.trim();
    if (!trimmed) return null;
    try { return JSON.parse(trimmed); } catch (e) { return payload; }
  }

  window.latchEscapeHtml = latchEscapeHtml;
  window.esc = latchEscapeHtml;

  window.__latchResult = function (id, ok, payloadJsonString) {
    var entry = pending[id];
    if (!entry) return;
    delete pending[id];
    var parsed = parsePayload(payloadJsonString);
    if (ok) {
      entry.resolve(parsed == null ? { ok: true } : parsed);
    } else {
      var message = 'error';
      if (parsed && typeof parsed === 'object' && parsed.error) message = String(parsed.error);
      else if (typeof parsed === 'string' && parsed) message = parsed;
      else if (payloadJsonString) message = String(payloadJsonString);
      entry.reject({ error: message });
    }
  };

  window.latchCall = function (action, payload) {
    return new Promise(function (resolve, reject) {
      var id = ++counter;
      pending[id] = { resolve: resolve, reject: reject };
      try {
        var handler = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.latch;
        if (!handler || typeof handler.postMessage !== 'function') {
          delete pending[id];
          reject({ error: 'bridge unavailable' });
          return;
        }
        handler.postMessage(JSON.stringify({ id: id, action: action, payload: payload || {} }));
      } catch (e) {
        delete pending[id];
        reject({ error: e && e.message ? String(e.message) : 'bridge unavailable' });
      }
    });
  };

  window.latchGo = function (page) {
    window.location.href = page;
  };

  // Custom titlebar controls: minimise, close to tray, and double-click to
  // maximise. Dragging comes from the CSS app-region on the titlebar.
  document.addEventListener('click', function (e) {
    var b = e.target.closest ? e.target.closest('[data-window-action]') : null;
    if (!b) return;
    var a = b.getAttribute('data-window-action');
    if (a === 'minimize') window.latchCall('windowMinimize', {});
    else if (a === 'close') window.latchCall('windowClose', {});
  });
  document.addEventListener('dblclick', function (e) {
    if (!e.target.closest || !e.target.closest('.titlebar') || e.target.closest('button')) return;
    window.latchCall('toggleMaximize', {});
  });

  // Approval prompt: shown when an agent wants to run a command that is not
  // allowlisted yet. Shows agent, secret name and exact command, never values.
  var approvalBanner = null;
  window.__latchPendingChanged = function () {
    window.latchCall('getState', {}).then(function (st) {
      var list = (st && st.pendingApprovals) || [];
      if (!approvalBanner) {
        approvalBanner = document.createElement('div');
        approvalBanner.className = 'latch-approval-banner';
        approvalBanner.hidden = true;
        document.body.appendChild(approvalBanner);
      }
      if (!list.length) { approvalBanner.hidden = true; return; }
      var p = list[0];
      approvalBanner.innerHTML = '';
      var txt = document.createElement('div');
      txt.className = 'latch-approval-text';
      txt.textContent = (p.agent || 'An agent') + ' wants to run: ' + (p.command || '') + ' with ' + (p.secret || 'a secret') + ' (' + (p.created || 'just now') + ')';
      approvalBanner.appendChild(txt);
      function mkBtn(label, cls, fn) {
        var b = document.createElement('button');
        b.type = 'button';
        b.className = 'btn btn-sm ' + cls;
        b.textContent = label;
        b.addEventListener('click', fn);
        approvalBanner.appendChild(b);
      }
      mkBtn('Approve once', 'btn-primary', function () {
        window.latchCall('approvePending', { id: p.id, always: false }).catch(function () {}).then(function () { window.__latchPendingChanged(); });
      });
      mkBtn('Approve always', 'btn-secondary', function () {
        window.latchCall('approvePending', { id: p.id, always: true }).catch(function () {}).then(function () { window.__latchPendingChanged(); });
      });
      mkBtn('Deny', 'btn-danger', function () {
        window.latchCall('denyPending', { id: p.id }).catch(function () {}).then(function () { window.__latchPendingChanged(); });
      });
      var note = document.createElement('span');
      note.className = 'meta';
      note.textContent = st.uiLocked ? 'Unlock Latch to decide.' : 'No answer in 2 minutes means deny.';
      approvalBanner.appendChild(note);
      approvalBanner.hidden = false;
    }).catch(function () {});
  };
  setInterval(function () { window.__latchPendingChanged(); }, 5000);

  // Styled dropdowns. A custom button and menu are built next to the native
  // select and kept in sync with it, so existing code reading select.value
  // keeps working while the popup itself looks like Latch.
  function closeSelectMenus(except) {
    document.querySelectorAll('.latch-select-menu').forEach(function (m) {
      if (m !== except) m.hidden = true;
    });
    document.querySelectorAll('.latch-select-btn').forEach(function (b) {
      if (!except || !except.contains(b)) b.setAttribute('aria-expanded', 'false');
    });
  }
  if (!window.__latchSelectDocBound) {
    window.__latchSelectDocBound = true;
    document.addEventListener('click', function (e) {
      if (!e.target.closest || !e.target.closest('.latch-select-ui')) closeSelectMenus(null);
    });
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') closeSelectMenus(null);
    });
  }

  function syncSelectUI(sel) {
    var ui = sel._latchUI;
    if (!ui) return;
    if (ui.buildMenu) ui.buildMenu();
    var opt = sel.options && sel.options[sel.selectedIndex];
    ui.label.textContent = opt ? opt.textContent : '';
  }

  function enhanceSelect(sel) {
    if (!sel) return;
    if (sel._latchUI) { syncSelectUI(sel); return; }
    sel.classList.add('latch-select-hidden');
    var root = document.createElement('div');
    root.className = 'latch-select-ui';
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'latch-select-btn';
    btn.setAttribute('aria-haspopup', 'listbox');
    btn.setAttribute('aria-expanded', 'false');
    var label = document.createElement('span');
    label.className = 'latch-select-label';
    var chev = document.createElement('span');
    chev.className = 'latch-select-chev';
    chev.textContent = '▾';
    btn.appendChild(label);
    btn.appendChild(chev);
    var menu = document.createElement('div');
    menu.className = 'latch-select-menu';
    menu.setAttribute('role', 'listbox');
    menu.hidden = true;
    root.appendChild(btn);
    root.appendChild(menu);
    sel.parentNode.insertBefore(root, sel.nextSibling);

    function buildMenu() {
      menu.innerHTML = '';
      Array.prototype.forEach.call(sel.options, function (opt) {
        var b = document.createElement('button');
        b.type = 'button';
        b.className = 'latch-select-opt' + (String(opt.value) === String(sel.value) ? ' sel' : '');
        b.setAttribute('role', 'option');
        b.textContent = opt.textContent;
        b.addEventListener('click', function (ev) {
          ev.stopPropagation();
          sel.value = opt.value;
          sel.dispatchEvent(new Event('change', { bubbles: true }));
          menu.hidden = true;
          btn.setAttribute('aria-expanded', 'false');
          syncSelectUI(sel);
          btn.focus();
        });
        menu.appendChild(b);
      });
    }

    sel._latchUI = { root: root, btn: btn, label: label, menu: menu, buildMenu: buildMenu };
    btn.addEventListener('click', function (e) {
      e.stopPropagation();
      var opening = menu.hidden;
      closeSelectMenus(opening ? menu : null);
      menu.hidden = !opening;
      btn.setAttribute('aria-expanded', opening ? 'true' : 'false');
      if (opening) syncSelectUI(sel);
    });
    btn.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') { menu.hidden = true; btn.setAttribute('aria-expanded', 'false'); }
      if (e.key === 'ArrowDown' && menu.hidden) { menu.hidden = false; btn.setAttribute('aria-expanded', 'true'); syncSelectUI(sel); }
    });
    syncSelectUI(sel);
  }

  window.latchEnhanceSelect = enhanceSelect;
  window.latchSyncSelect = syncSelectUI;
  window.latchEnhanceSelects = function () {
    document.querySelectorAll('select[data-latch-select]').forEach(function (s) { enhanceSelect(s); });
  };
})();
