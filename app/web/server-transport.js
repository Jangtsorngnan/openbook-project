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
  let transferring = false;
  async function transfer(blob, ext) {
    if (!(isIOS || isAndroid) || !['json','docx','zip'].includes(ext)) throw unavailable();
    if (transferring) throw Error('已有文件正在传输');
    if (!blob.size || blob.size > 160 * 1024 * 1024) throw Error('请提供 160 MiB 以内的非空文件');
    transferring = true;
    try {
      const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), n=>n.toString(16).padStart(2,'0')).join('');
      const prefix = '/api/transfer/'+ext+'/'+id+'/'+blob.size+'/';
      async function send(offset, body) {
        const response = await nativeRequest(prefix+offset, {method:'POST', body});
        if (!response.ok) throw Error((await response.json()).detail || '文件传输失败');
      }
      for (let at=0; at<blob.size; at+=49152) {
        const bytes = new Uint8Array(await blob.slice(at,at+49152).arrayBuffer());
        let raw = '';
        for(let n=0; n<bytes.length; n+=4096) raw += String.fromCharCode(...bytes.subarray(n,n+4096));
        await send(at,btoa(raw));
      }
      await send('finish');
    } finally { transferring = false; }
  }
  async function save(blob, name) {
    if (isIOS || isAndroid) return transfer(blob, name.endsWith('.docx') ? 'docx' : 'json');
    const a=document.createElement('a');
    a.download=name;
    a.href=URL.createObjectURL(blob);
    a.click();
    setTimeout(()=>URL.revokeObjectURL(a.href),30000);
  }
  // Route hardware keys only while the existing e-ink controls are usable.
  if (isAndroid && typeof document!=='undefined') document.addEventListener('DOMContentLoaded', () => {
    const bar=document.querySelector('#einkBar');
    if(!bar)return;
    let last;
    const sync=()=>{
      const active=!bar.hidden&&!document.hidden&&!document.querySelector('dialog[open]')&&
        !document.activeElement?.closest('input,textarea,select,[contenteditable=true],#aiDrawer');
      if(last===active)return;
      window.openBookRead?.postMessage(active?'paging:on':'paging:off');
      last=active;
    };
    const observer=new MutationObserver(sync);
    observer.observe(bar,{attributes:true,attributeFilter:['hidden']});
    document.querySelectorAll('dialog').forEach(d=>observer.observe(d,{attributes:true,attributeFilter:['open']}));
    for(const event of ['focusin','focusout','visibilitychange'])document.addEventListener(event,()=>queueMicrotask(sync));
    sync();
  });
  window.OpenBookTransport = Object.freeze({
    save, importPackage: file=>transfer(file,'zip'),
    native: isIOS || isAndroid,
    request: (path, options) => (isIOS || isAndroid) ? nativeRequest(path, options) : fetch(path, options)
  });
})();
