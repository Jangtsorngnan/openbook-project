'use strict';

const OpenBookOffline = (() => {
  const available = !window.OpenBookTransport?.native && window.isSecureContext && 'serviceWorker' in navigator;
  let worker;
  function active() {
    if (!worker) worker = navigator.serviceWorker.register('/offline-worker.js', { scope: '/' })
      .then(() => navigator.serviceWorker.ready).then(registration => registration.active)
      .catch(error => { worker = undefined; throw error; });
    return worker;
  }
  async function send(type, options = {}) {
    if (!available) throw Error('此地址不支持离线保存，请使用 HTTPS');
    const receiver = await active();
    if (!receiver) throw Error('离线保存尚未就绪');
    return new Promise((resolve, reject) => {
      const message = new MessageChannel();
      const finish = (fn, value) => { clearTimeout(timer); message.port1.close(); fn(value); };
      const timer = setTimeout(() => finish(reject, Error('离线操作仍在进行，请稍后查看')), 180000);
      message.port1.onmessage = ({ data }) => data.error ?
        finish(reject, Error(data.error)) : finish(resolve, data.value);
      receiver.postMessage({ type, ...options }, [message.port2]);
    });
  }
  return { available, send };
})();
