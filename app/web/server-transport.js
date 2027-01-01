'use strict';
// Explicit server transport: normal browsers keep fetch. iOS custom schemes
// cannot rely on WebKit fetch; Android uses the same typed native request gate.
// Never use a native bridge for arbitrary URLs or fall back to network on IPC failure.
(() => {
  const isIOS = location.protocol === 'openbook-app:' && location.hostname === 'reader';
  const isAndroid = location.protocol === 'https:' && location.hostname === 'appassets.androidplatform.net';
  let androidSequence = 0;
  let androidListener = null;
  const androidPending = new Map();
  const unavailable = () => Error('本机阅读服务暂不可用');
  const abortError = () => new DOMException('Request aborted', 'AbortError');
  async function nativeRequest(path, options = {}) {
    if (typeof path !== 'string' || !path.startsWith('/api/') || path.includes('#') ||
        path.length > 4096 || (options.body != null &&
          (typeof options.body !== 'string' || options.body.length > 65536)) ||
        !['GET', 'HEAD', 'POST', 'DELETE'].includes(options.method || 'GET')) {
      throw Error('本机阅读服务不支持此请求');
    }
    const handler = isIOS ? window.webkit?.messageHandlers?.openBookRead : window.openBookRead;
    if (!handler || typeof handler.postMessage !== 'function') throw unavailable();
    const signal = options.signal;
    if (signal?.aborted) throw abortError();
    let removeAbort = () => {};
    // Request is read-only. Cancel the JS consumer immediately; native queue
    // bounds and Rust's deadline still apply to the underlying request.
    const aborted = new Promise((_, reject) => {
      if (!signal) return;
      const cancel = () => reject(abortError());
      signal.addEventListener('abort', cancel, {once:true});
      removeAbort = () => signal.removeEventListener('abort', cancel);
    });
    let id;
    try {
      const payload = {path, method:options.method || 'GET',
        ...(options.body != null ? {body:options.body} : {})};
      let pending;
      if (isIOS) pending = handler.postMessage(payload);
      else {
        if (androidListener !== handler) {
          androidListener = handler;
          handler.onmessage = event => {
            try {
              const reply = JSON.parse(event.data);
              const entry = androidPending.get(reply.id);
              if (!entry) return;
              androidPending.delete(reply.id);
              if (reply.error) entry.reject(Error(String(reply.error)));
              else entry.resolve(reply.result);
            } catch {}
          };
        }
        if (androidPending.size >= 8) throw unavailable();
        id = String(++androidSequence);
        pending = new Promise((resolve, reject) => {
          androidPending.set(id, {resolve,reject});
          try { handler.postMessage(JSON.stringify({id,...payload})); }
          catch (error) { androidPending.delete(id); reject(error); }
        });
      }
      const result = await Promise.race([pending, aborted]);
      if (!result || !Number.isInteger(result.status) || result.status < 200 ||
          result.status > 599 || (result.status >= 300 && result.status < 400) ||
          typeof result.body_b64 !== 'string' || result.body_b64.length > 5592408 ||
          !result.headers || typeof result.headers !== 'object') throw unavailable();
      const raw = atob(result.body_b64);
      const bytes = new Uint8Array(raw.length);
      for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
      // Fetch Response disallows a body for these statuses.
      const body = options.method === 'HEAD' || [204, 205, 304].includes(result.status) ? null : bytes;
      return new Response(body, {status:result.status, headers:result.headers});
    } finally { removeAbort(); if (id !== undefined) androidPending.delete(id); }
  }
  window.OpenBookTransport = Object.freeze({
    native: isIOS || isAndroid,
    request: (path, options) => (isIOS || isAndroid) ? nativeRequest(path, options) : fetch(path, options)
  });
})();
