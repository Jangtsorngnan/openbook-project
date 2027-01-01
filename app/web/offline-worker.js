'use strict';

// Only explicit reader downloads populate the caches. No session-bearing HTTP
// response is ever put into them. A pointer is updated after complete validation.
const NS = 'openbook-offline-v1:', INDEX = NS + 'index';
const BOOKS_KEY = '/__openbook_offline/books', SHELL_KEY = '/__openbook_offline/shell';
const AGE = 7 * 86400 * 1000, MAX_BOOKS = 8;
const allowedShell = /^\/web\/(?:index\.html|icon\.svg|(?:app|reader|word|ai|server-transport|offline-client|library-sources|text-sources|text-formats|public-source-reader|browser-library|sha256|contribution-review)\.js|(?:reader|style|ai|offline|contribution-review)\.css)(?:\?v=[\w.-]+)?$/;
const bookId = /^[a-z0-9-]{1,64}$/;
const sha = /^[a-f0-9]{64}$/;
const maxBytes = 160 * 1024 * 1024;
let queue = Promise.resolve();

self.addEventListener('install', e => e.waitUntil(self.skipWaiting()));
self.addEventListener('activate', e => e.waitUntil(self.clients.claim()));

const url = path => new URL(path, self.location.origin).href;
async function getIndex(key, fallback) {
  const index = await caches.open(INDEX);
  const response = await index.match(url(key));
  return response ? response.json() : fallback;
}
async function putIndex(key, value) {
  const index = await caches.open(INDEX);
  await index.put(url(key), new Response(JSON.stringify(value), {
    headers: { 'Content-Type': 'application/json' }
  }));
}
async function getFrom(name, path) {
  return name ? caches.match(url(path), { cacheName: name }) : undefined;
}
const usable = record => record && Date.now() <= record.until;
async function fresh(path) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 30000);
  try {
    return await fetch(url(path), { credentials: 'omit', cache: 'no-store', redirect: 'error',
      signal: controller.signal });
  } finally { clearTimeout(timer); }
}
async function booksIndex() {
  const books = await getIndex(BOOKS_KEY, []);
  return Array.isArray(books) ? books : [];
}
async function removeBook(id) {
  const old = await booksIndex();
  await putIndex(BOOKS_KEY, old.filter(record => record.book.id !== id));
  for (const record of old) if (record.book.id === id) await caches.delete(record.cache);
}
async function sweep() {
  const books = await booksIndex();
  const live = books.filter(usable);
  if (live.length !== books.length) await putIndex(BOOKS_KEY, live);
  const shell = await getIndex(SHELL_KEY, null);
  const keep = new Set(live.map(record => record.cache));
  if (shell) keep.add(shell);
  for (const name of await caches.keys()) {
    if (name.startsWith(NS) && name !== INDEX && !keep.has(name)) await caches.delete(name);
  }
  return live;
}
function hex(value) {
  return [...new Uint8Array(value)].map(x => x.toString(16).padStart(2, '0')).join('');
}
async function manifest(id) {
  const r = await fresh('/api/offline/book/' + id);
  if (r.status === 404) return null;
  if (!r.ok) throw Error('暂时无法检查可下载的章节');
  const data = await r.json();
  if (!sha.test(data.revision) || data.book?.id !== id || data.book?.public !== true) {
    throw Error('离线清单无效');
  }
  const prefix = '/api/book/' + id;
  const files = Object.entries(data.files ?? {});
  let size = 0;
  if (!files.length || files.length > 2500 || !Object.hasOwn(data.files, prefix)) {
    throw Error('离线清单无效');
  }
  for (const [path, info] of files) {
    const tail = path.slice(prefix.length);
    const validPath = path.startsWith(prefix) && (
      tail === '' || tail === '/cover' ||
      /^\/chapter\/[\w%-]+$/.test(tail) ||
      /^\/image\/[a-f0-9]{32}\.(?:png|jpe?g|webp|gif)$/.test(tail));
    if (!validPath || !sha.test(info?.sha256) || !Number.isInteger(info.bytes) ||
        info.bytes < 0 || info.bytes > 32 * 1024 * 1024) throw Error('离线清单无效');
    size += info.bytes;
  }
  if (size > maxBytes) throw Error('书籍超过离线保存大小限制');
  return data;
}
async function copyShell() {
  // Use references from the same fetched HTML, not a hardcoded release query tag.
  const page = await fresh('/');
  if (!page.ok || !page.headers.get('Content-Type')?.startsWith('text/html')) throw Error('读书页无法保存');
  const html = await page.clone().text();
  const old = await getIndex(SHELL_KEY, null);
  const previous = await getFrom(old, '/');
  const paths = [...new Set([...html.matchAll(/\b(?:src|href|data-offline-module)=["'](\/web\/[^"'<>]+)["']/g)]
    .map(match => match[1]).filter(path => allowedShell.test(path)))];
  if (!paths.some(path => path.startsWith('/web/app.js')) ||
      !paths.some(path => path.startsWith('/web/reader.js'))) throw Error('读书页不完整');
  if (previous && await previous.text() === html) {
    const stored = new Set((await (await caches.open(old)).keys()).map(request => request.url));
    if (paths.every(path => stored.has(url(path)))) return;
  }
  const name = NS + 'shell:' + crypto.randomUUID();
  const next = await caches.open(name);
  try {
    await next.put(url('/'), page);
    for (const path of paths) {
      const asset = await fresh(path);
      if (!asset.ok) throw Error('读书页无法完整保存');
      await next.put(url(path), asset);
    }
    await putIndex(SHELL_KEY, name);
    // Old caches are reclaimed on the next operation.
  } catch (error) {
    await caches.delete(name);
    throw error;
  }
}
async function verifiedFile(path, info, cacheResponse=false) {
  const response = await fresh(path);
  if (!response.ok) throw Error('未取到全部章节，保留已保存版本');
  const body = await (cacheResponse?response.clone():response).arrayBuffer();
  if (body.byteLength !== info.bytes || hex(await crypto.subtle.digest('SHA-256', body)) !== info.sha256) {
    throw Error('书籍正在更新，请稍后重试');
  }
  return {body,response,type:response.headers.get('content-type')?.split(';')[0]};
}
// Convert only the public snapshot into a portable manuscript. No book cache
// is created for a folder download, and the worker never sees a folder handle.
async function folderBook(id) {
  if (!bookId.test(id)) throw Error('书目无效');
  const snapshot = await manifest(id);
  if (!snapshot) throw Error('此书已不可下载');
  const prefix = '/api/book/'+id, files = new Map();
  const put = (path,data) => files.set('数据/'+path,new TextEncoder().encode(JSON.stringify(data)));
  const readJSON = body => JSON.parse(new TextDecoder().decode(body));
  const meta = readJSON((await verifiedFile(prefix,snapshot.files[prefix])).body);
  const {edition,toc} = meta;
  if (meta.id!==id || !meta.public || !/^[\p{L}\p{N}_-]+$/u.test(edition) ||
      ['译文','原文','资源','参考','术语','__proto__','constructor','prototype'].includes(edition)) throw Error('书籍版次无效');
  const chapters = toc.map(c=>c.id);
  const project = {...meta,source_revision:snapshot.revision,editions:[edition]};
  if(meta.edition_languages)project.edition_languages={[edition]:meta.edition_languages[edition]};
  const language=String(project.edition_languages?.[edition]||project.target_language||'').toLowerCase().replaceAll('_','-');
  const lang=language.length<=35&&/^[a-z]{2,3}(?:-[a-z0-9]{2,8})*$/.test(language)?language:'und';
  project.edition_languages={[edition]:lang};
  delete project.public;
  put('项目.json',project);
  for (const [path,info] of Object.entries(snapshot.files)) {
    if (path===prefix) continue;
    const {body,type}=await verifiedFile(path,info);
    const tail=path.slice(prefix.length);
    if (tail==='/cover') {
      const ext={'image/png':'png','image/jpeg':'jpg','image/webp':'webp','image/svg+xml':'svg'}[type];
      if(!ext)throw Error('无法识别书籍封面');
      files.set('数据/资源/封面.'+ext,new Uint8Array(body));
    } else if(tail.startsWith('/image/')) {
      files.set('数据/资源/'+tail.slice(7),new Uint8Array(body));
    } else {
      const code=decodeURIComponent(tail.slice(9));
      if(!chapters.includes(code))throw Error('章节与目录不符');
      const translations=Object.create(null);
      const blocks=readJSON(body).map(({id,kind,text,level,image,translated})=>{
        if(translated)translations[id]=translated;
        const block={id,kind,text,level};
        if(kind==='figure'&&image){
          if(!Object.hasOwn(snapshot.files,prefix+'/image/'+image))throw Error('插图不完整');
          block.asset='数据/资源/'+image;
        }
        return block;
      });
      put('原文/'+code+'.json',blocks);
      if(Object.keys(translations).length)put('译文/'+lang+'/'+edition+'/'+code+'.json',translations);
    }
  }
  if ((await manifest(id))?.revision!==snapshot.revision) throw Error('书籍正在更新，请稍后重试');
  await copyShell();
  return {id,files,chapters,summary:{title:meta.title,source_revision:snapshot.revision,library_source:'本站书库'}};
}
async function download(id, refreshOnly) {
  if (!bookId.test(id)) throw Error('书目无效');
  const records = await sweep();
  const old = records.find(record => record.book.id === id);
  if (refreshOnly && !old) return { saved: false };
  if (!old && records.length >= MAX_BOOKS) throw Error('已保存太多本书，请先移除一本');
  const next = await manifest(id);
  if (!next) {
    if (old) await removeBook(id);
    return { saved: false };
  }
  if (old?.revision === next.revision) {
    await copyShell();
    // Renew only on authoritative public confirmation.
    await putIndex(BOOKS_KEY, records.map(record => record === old ? { ...old, until: Date.now() + AGE } : record));
    return { saved: true, unchanged: true };
  }

  const name = NS + 'book:' + id + ':' + crypto.randomUUID();
  const target = await caches.open(name);
  try {
    for (const [path, info] of Object.entries(next.files)) {
      let response;
      if (old?.files[path]?.sha256 === info.sha256) response = await getFrom(old.cache, path);
      if (!response) {
        response=(await verifiedFile(path,info,true)).response;
      }
      await target.put(url(path), response);
    }
    const confirmed = await manifest(id);
    if (!confirmed) {
      if (old) await removeBook(id);
      await caches.delete(name);
      return { saved: false };
    }
    if (confirmed.revision !== next.revision) throw Error('书籍正在更新，请稍后重试');
    // Keep the previous shell fully usable on a failed book update.
    await copyShell();
    await putIndex(BOOKS_KEY, [...records.filter(item => item.book.id !== id), {
      book: next.book, revision: next.revision, files: next.files, cache: name, until: Date.now() + AGE
    }]);
    return { saved: true };
  } catch (error) {
    await caches.delete(name);
    throw error;
  }
}
self.addEventListener('message', e => {
  const port = e.ports[0], data = e.data;
  if (!port || !data) return;
  const job = queue.catch(() => {}).then(async () => {
    if(data.type==='shell'){await copyShell();return {saved:true};}
    if(data.type==='folder')return folderBook(data.id);
    if (data.type === 'list' || data.type === 'reconcile') {
      const saved = await sweep();
      if(data.type==='shell'){await copyShell();return {saved:true};}
    if (data.type === 'list') return saved.map(record => record.book.id);
      if (!Array.isArray(data.ids) || !data.ids.every(id => typeof id === 'string' && bookId.test(id))) return [];
      const publicIds = new Set(data.ids);
      const kept = saved.filter(record => publicIds.has(record.book.id));
      if (kept.length !== saved.length) {
        await putIndex(BOOKS_KEY, kept);
        for (const record of saved) if (!publicIds.has(record.book.id)) await caches.delete(record.cache);
      }
      return kept.map(record => record.book.id);
    }
    if (data.type === 'save' || data.type === 'refresh') return download(data.id, data.type === 'refresh');
    if (data.type === 'remove' && bookId.test(data.id)) { await removeBook(data.id); return { saved: false }; }
    throw Error('未知的离线操作');
  });
  queue = job;
  e.waitUntil(job.then(value => port.postMessage({ value }, value?.files instanceof Map ?
    [...value.files.values()].map(bytes=>bytes.buffer) : []), error => port.postMessage({
    error: error?.name === 'QuotaExceededError' ? '存储空间不足，保留已保存版本' :
      ['AbortError','TypeError'].includes(error?.name) ? '网络暂不可用，保留已保存版本' : (error?.message || '无法保存此书')
  })));
});

async function fallback(path, key) {
  try {
    if (path === '/' || allowedShell.test(path)) {
      const shell = await getIndex(SHELL_KEY, null);
      return await getFrom(shell, path);
    }
    const books = (await booksIndex()).filter(usable);
    if (path === '/api/books') return new Response(JSON.stringify({
      admin: false, books: books.map(record => record.book), offline: true, direct_view: false
    }), { headers: { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' } });
    const book = books.find(record => record.book.id === key);
    if (!book || !Object.hasOwn(book.files, path)) return;
    return await getFrom(book.cache, path);
  } catch {
    // Browser storage can be disabled or evicted.
  }
}
self.addEventListener('fetch', e => {
  if (e.request.method !== 'GET') return;
  const dest = new URL(e.request.url);
  if (dest.origin !== self.location.origin) return;
  // A mode link opens the same reader shell; never strip parameters from API/asset requests.
  const modeLink = e.request.mode === 'navigate' && dest.pathname === '/' &&
    dest.searchParams.size === 1 && ['pure', 'parallel', 'desk'].includes(dest.searchParams.get('mode'));
  const path = modeLink || (e.request.mode==='navigate'&&dest.pathname==='/public-read') ? '/' : dest.pathname + dest.search;
  const book = dest.pathname.match(/^\/api\/book\/([a-z0-9-]{1,64})(?:\/|$)/);
  if (path !== '/' && path !== '/api/books' && !allowedShell.test(path) && (!book || dest.search)) return;
  e.respondWith(fetch(e.request).catch(async error => {
    const saved = await fallback(path, book?.[1]);
    if (saved) return saved;
    throw error;
  }));
});
