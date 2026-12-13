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
})();
