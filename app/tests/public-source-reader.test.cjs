const test=require('node:test'), assert=require('node:assert/strict'), fs=require('node:fs'),path=require('node:path');
const {createHash,webcrypto}=require('node:crypto'),vm=require('node:vm');
const shaCode=fs.readFileSync(path.join(__dirname,'../web/sha256.js'),'utf8').replaceAll('export async function ','async function ');
const code=shaCode+'\n'+fs.readFileSync(path.join(__dirname,'../web/public-source-reader.js'),'utf8').replaceAll('export async function ','async function ').replace("import {sha256 as sha} from './sha256.js?v=1';",'const sha=sha256;');
const hash=x=>createHash('sha256').update(x).digest('hex'), encode=JSON.stringify;
const ROOT='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/sources.json';
const BUILTIN='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json';
const MIRROR='https://gitee.com/api/v5/repos/bywms233_admin/openbook-public-library/contents/catalog.json?ref=main';
function fixture(books,{blocks,catalogFields={},canonical=false}={}){
  const routes=new Map(),calls=[],timers=[],sources=[],cache=new Map();
  for(const [i,title] of books.entries()){
    const raw='https://source'+i+'.example/目录/catalog.json',url=canonical?new URL(raw).href:raw,id=hash(url);sources.push({id,url,name:title,kind:'community'});
    const content={'数据/原文/C001.json':blocks??[{id:'B1',kind:'paragraph',text:'hello'}],'数据/译文/zh/V1/C001.json':{B1:title},'数据/译文/zh/V2/C001.json':{B1:''},'数据/译文/ja/JA/C001.json':{B1:'こんにちは'},'数据/参考/版本继承/V2.json':{},'数据/项目.json':{edition_languages:{V1:'zh',V2:'zh',JA:'ja'}}};
    const endpoint=p=>new URL(p,url).href,files=Object.entries(content).map(([p,d])=>{
      const t=encode(d);routes.set(endpoint('书/'+p),t);return {path:p,sha256:hash(t),bytes:Buffer.byteLength(t)};
    }),bytes=files.reduce((n,f)=>n+f.bytes,0),manifest=encode({schema:1,id:'same',edition:'V1',chapters:['C001'],files,bytes});
    routes.set(endpoint('书/manifest.json'),manifest);
    routes.set(url,encode({schema:1,books:[{id:'same',title,path:'书',edition:'V1',edition_languages:{V1:'zh',V2:'zh',JA:'ja'},...catalogFields,bytes,locator:{kind:'repo-relative',manifest:'书/manifest.json',sha256:hash(manifest)}}]}));
  }
  routes.set('/api/public-sources',encode(sources));
  return {sources,routes,calls,timers,cache,open(i=0,local=null,options={}){
    function node(tag){return {tag,children:[],replaceChildren(){this.children=[]},append(...children){this.children.push(...children)}}}
    const pick=node('select'),loc={search:i==null?'':'?source='+sources[i].id,origin:'https://reader.example'};
    this.lastPicker=pick;
    const context={URL,URLSearchParams,TextEncoder,TextDecoder,AbortController,atob,setTimeout:(fn,ms)=>{timers.push(ms);return setTimeout(fn,ms);},clearTimeout,crypto:options.forceSoftware?{}:webcrypto,BookLanguages:{code:x=>x||''},location:loc,
      document:{querySelector:()=>pick,createElement:node},local,options,
      localStorage:{getItem:k=>cache.get(k)??null,setItem:(k,v)=>cache.set(k,v),get length(){return cache.size},key:i=>[...cache.keys()][i]},
      fetch:async (u,opts)=>{calls.push(u);assert.equal(opts.credentials,'omit');assert.equal(opts.redirect,'error');
        if(!routes.has(u))throw Error('unexpected request '+u);const v=routes.get(u);return typeof v==='string'?new Response(v):new Response(v.body,{status:v.status??200,headers:v.headers??{}})}};
    return vm.runInNewContext(code+';openPublicShelf(local,options)',context);
  }};
}
test('browser-only public sources browse without body requests, fetch selected chapter, isolate same IDs and honor standalone snapshots',async()=>{
  const f=fixture(['A','B']);let a=await f.open(),b=await f.open(1);const aID=(await a.request('books')).books[0].id,bID=(await b.request('books')).books[0].id;
  assert.notEqual(aID,bID);assert.equal(f.calls.length,4);assert.equal(f.calls.filter(x=>x.endsWith('catalog.json')).length,2);
  const path=id=>'book/'+id+'/chapter/C001?edition=';
  assert.equal((await a.request(path(aID)+'V1'))[0].translated,'A');assert.equal((await b.request(path(bID)+'V1'))[0].translated,'B');
  assert.equal((await a.request(path(aID)+'JA'))[0].translated,'こんにちは');assert.equal((await a.request(path(aID)+'V2'))[0].translated,'');
  await assert.rejects(()=>a.request(path(bID)+'V1'));assert.equal(f.calls.filter(x=>x.startsWith('/api/book')).length,0);
});
test('reject corrupt chapter; no automatic site proxy and next attempt can retry',async()=>{
  const f=fixture(['A']),a=await f.open(),id=(await a.request('books')).books[0].id,k=[...f.routes.keys()].find(k=>decodeURI(k).endsWith('/V1/C001.json')),old=f.routes.get(k);
  f.routes.set(k,'{}');await assert.rejects(()=>a.request('book/'+id+'/chapter/C001'),/校验/);
  f.routes.set(k,old);assert.equal((await a.request('book/'+id+'/chapter/C001'))[0].translated,'A');
});

test('valid hashes do not make textless, gap-only, or unusable figure chapters readable',async()=>{
  for(const blocks of [[{id:'b',kind:'paragraph',text:'  '}],[{id:'g',kind:'gap',text:'ignore'}],[{id:'f',kind:'figure',asset:'数据/资源/absent.svg'}]]){
    const a=await fixture(['A'],{blocks}).open(),id=(await a.request('books')).books[0].id;
    await assert.rejects(()=>a.request('book/'+id+'/chapter/C001'),/没有可读/);
  }
});
test('malformed optional language metadata is normalized before shelf rendering',async()=>{
  for(const [input,expected] of [[{translation_languages:'zh',edition_languages:['invalid']},[[],{}]],[{translation_languages:['zh',{},null,'ja','zh'],edition_languages:{V1:'zh',V2:123}},[['zh','ja'],{V1:'zh'}]]]){
    const a=await fixture(['A'],{catalogFields:input}).open(),b=(await a.request('books')).books[0];
    assert.deepEqual(JSON.parse(JSON.stringify([b.translation_languages,b.edition_languages])),expected);
  }
});

test('federated source categories are grouped and disabled branches cannot be fetched',async()=>{
  const f=fixture(['A','B']);
  f.sources[0]={...f.sources[0],kind:'official',category:'艺术',description:'公开艺术分仓',status:'active',transport_url:'/api/public-library/catalog.json'};
  f.sources[1]={...f.sources[1],category:'社科',status:'disabled'};
  f.routes.set('/api/public-sources',encode(f.sources));
  const a=await f.open(0);
  assert.equal((await a.request('books')).books[0].title,'A');
  const group=f.lastPicker.children.find(g=>g.label==='官方 · 艺术');
  assert.equal(group.children[0].title,'公开艺术分仓');
  assert.ok(!f.lastPicker.children.some(g=>g.label?.includes('社科')));
  assert.deepEqual(f.calls,['/api/public-sources',f.sources[0].url]);
  f.calls.length=0;
  const paused=await f.open(1);
  assert.equal((await paused.request('books')).books.length,0);
  assert.match(paused.error.message,/撤回/);
  assert.deepEqual(f.calls,['/api/public-sources']);
});
test('default is the builtin canonical catalog even when additional sources are official',async()=>{
  const f=fixture(['A','B']);
  f.sources[0].kind=f.sources[1].kind='official';
  const builtin='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json';
  f.routes.set(builtin,f.routes.get(f.sources[0].url));
  f.routes.set('/api/public-sources',encode(f.sources));
  const a=await f.open(null);
  assert.equal(a.source.url,builtin);
  assert.deepEqual(f.calls,['/api/public-sources',builtin]);
});

test('a noncanonical URL cannot impersonate the builtin source identity',async()=>{
  const f=fixture(['A','B']);
  const builtin='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json';
  f.routes.set(builtin,f.routes.get(f.sources[1].url));
  f.sources[0]={...f.sources[0],id:hash(builtin),kind:'official',transport_url:'/api/public-library/catalog.json'};
  f.routes.set('/api/public-sources',encode(f.sources));
  const a=await f.open(null);
  assert.equal(a.source.url,builtin);
  assert.equal((await a.request('books')).books[0].title,'B');
  assert.deepEqual(f.calls,['/api/public-sources',builtin]);
});

const rootOf=(sources,revision='rev-1')=>encode({schema:1,revision,sources:sources.map(s=>({status:'active',category:'',description:'',...s}))});
const site=(sources,kind='configured',at)=>({body:encode(['git','cache'].includes(kind)?sources.map(s=>({status:'active',category:'',description:'',...s})):sources),headers:{'X-OpenBook-Registry':kind,...(at?{'X-OpenBook-Registry-Time':String(at)}:{})}});
test('configured website including empty configuration is authoritative, no Git root fetch',async()=>{
  const f=fixture(['A','B'],{canonical:true});
  f.routes.set('/api/public-sources',site(f.sources));
  f.routes.set(ROOT,rootOf(f.sources));
  const a=await f.open(0);
  assert.equal((await a.request('books')).books[0].title,'A');
  assert.deepEqual(f.calls,['/api/public-sources',f.sources[0].url]);
  f.calls.length=0;f.routes.set('/api/public-sources',site(f.sources,'git',Date.now()));
  await f.open(0);assert.deepEqual(f.calls,['/api/public-sources',f.sources[0].url]);
  f.calls.length=0;f.routes.set('/api/public-sources',site([]));f.routes.set(BUILTIN,f.routes.get(f.sources[0].url));
  const builtin=await f.open(null);assert.equal(builtin.source.url,BUILTIN);
  assert.deepEqual(f.calls,['/api/public-sources',BUILTIN]);
});
test('missing website or builtin-only marked response falls back to fixed Git registry; no unselected catalog or chapter fetched',async()=>{
  const f=fixture(['A','B'],{canonical:true});
  f.routes.set('/api/public-sources',site([],'builtin'));f.routes.set(ROOT,rootOf(f.sources));
  const a=await f.open(0);assert.equal((await a.request('books')).books.length,1);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT,f.sources[0].url]);
  f.calls.length=0;f.routes.delete('/api/public-sources');
  const b=await f.open(1);
  assert.notEqual((await a.request('books')).books[0].id,(await b.request('books')).books[0].id);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT,f.sources[1].url]);
});
test('bad Git root never replaces validated cache; stale registration can browse cached directory but cannot fetch new content',async()=>{
  const f=fixture(['A','B'],{canonical:true});
  f.routes.delete('/api/public-sources');f.routes.set(ROOT,rootOf([{...f.sources[0],name:'书'.repeat(40),category:'📚'.repeat(40)},f.sources[1]]));
  await f.open(0);
  const prior=f.cache.get('obl.publicRegistry.v1');
  const badRoots=[
    rootOf([{...f.sources[0],id:'a'.repeat(64)}]),
    rootOf([{...f.sources[0],name:'书'.repeat(41)}]),
    rootOf([{...f.sources[0],category:'📚'.repeat(41)}]),
    rootOf([{...f.sources[0],description:'bad\u0085'}]),
    encode({schema:1,revision:'missing-category',sources:[{...f.sources[0],status:'active',description:''}]}),
    encode({schema:1,revision:'missing-description',sources:[{...f.sources[0],status:'active',category:''}]}),
    rootOf(f.sources,'../invalid'),
    rootOf([f.sources[0],f.sources[0]]),
    rootOf(Array.from({length:32},(_,i)=>({...f.sources[0],name:String(i)}))),
    rootOf([{id:hash(BUILTIN),url:BUILTIN,kind:'official',name:'冒用内置'}]),
    'x'.repeat(64*1024+1)
  ];
  for(const bad of badRoots){
    f.routes.set(ROOT,bad);f.calls.length=0;
    const a=await f.open(0),books=(await a.request('books')).books;
    assert.equal(books[0].title,'A');assert.equal(a.source.stale,true);
    assert.equal(f.cache.get('obl.publicRegistry.v1'),prior);
    assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
    await assert.rejects(()=>a.request('book/'+books[0].id+'/chapter/C001'),/登记目录离线/);
    assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
  }
  f.routes.delete(ROOT);f.calls.length=0;
  const stale=await f.open(0);assert.equal(stale.source.stale,true);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
});
test('valid root withdrawal removes an old registration, independent local copy and deliberate subscription survive',async()=>{
  const f=fixture(['A','B'],{canonical:true});
  f.routes.delete('/api/public-sources');f.routes.set(ROOT,rootOf(f.sources));
  await f.open(0);f.routes.set(ROOT,rootOf([{...f.sources[0],status:'disabled'},f.sources[1]],'rev-2'));
  const saved={id:'local-existing',title:'私人副本'};
  const local={subscriptions:async()=>[],books:async()=>[saved]};
  f.calls.length=0;const removed=await f.open(0,local);
  assert.match(removed.error.message,/撤回/);
  assert.deepEqual(JSON.parse(JSON.stringify((await removed.request('books')).books)),[saved]);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
  const explicit={...local,subscriptions:async()=>[{...f.sources[0],kind:'custom'}]};
  f.calls.length=0;const manual=await f.open(0,explicit);
  assert.equal(manual.source.kind,'custom');
  assert.equal((await manual.request('books')).books.length,2);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT,f.sources[0].url]);
  // If both transports go down now, the last effective index must not resurrect A.
  f.routes.delete(ROOT);f.calls.length=0;
  const stillRemoved=await f.open(0,local);assert.match(stillRemoved.error.message,/撤回/);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
  // An older Git snapshot served by a backend may not roll back the browser's
  // more recently verified withdrawal.
  f.routes.set('/api/public-sources',site(f.sources,'git',Date.now()-60000));
  f.calls.length=0;const old=await f.open(0,local);
  assert.match(old.error.message,/撤回/);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
});
test('marked backend cache is used only if fresher and fixed Git is unreachable',async()=>{
  const f=fixture(['A'],{canonical:true});
  const at=Date.now()-1000;
  f.routes.set('/api/public-sources',site(f.sources,'cache',at));
  const stale=await f.open(0);
  assert.equal(stale.source.stale,true);assert.equal(stale.source.cacheAt,at);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
});

test('validated Git response preserves backend fetch timestamp and missing/future timestamps do not become fresh',async()=>{
  const f=fixture(['A'],{canonical:true}),at=Date.now()-1000;
  f.routes.set('/api/public-sources',site(f.sources,'git',at));
  const a=await f.open(0);
  assert.equal(a.source.stale,undefined);
  assert.equal(JSON.parse(f.cache.get('obl.publicRegistry.v1')).at,at);
  assert.deepEqual(f.calls,['/api/public-sources',f.sources[0].url]);
  f.calls.length=0;await f.open(0);
  assert.equal(JSON.parse(f.cache.get('obl.publicRegistry.v1')).at,at);
  assert.deepEqual(f.calls,['/api/public-sources',f.sources[0].url]);
  for(const time of [undefined,Date.now()+60000]){
    f.cache.clear();f.calls.length=0;
    f.routes.set('/api/public-sources',site(f.sources,'git',time));f.routes.delete(ROOT);
    const stale=await f.open(0);
    assert.equal(stale.source.stale,true);assert.equal(stale.source.cacheAt,null);
    assert.ok(!f.cache.has('obl.publicRegistry.v1'));
    assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
  }
  f.calls.length=0;f.routes.set(ROOT,rootOf(f.sources));
  const fresh=await f.open(0);
  assert.equal(fresh.source.stale,undefined);
  assert.ok(JSON.parse(f.cache.get('obl.publicRegistry.v1')).at>at);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT,f.sources[0].url]);
});

test('marked Git and cache must satisfy required root fields and canonical URL before use',async()=>{
  const f=fixture(['A'],{canonical:true}),s=f.sources[0],at=Date.now()-1000;
  const raw='https://raw.githubusercontent.com/OWNER/books/main/catalog.json';
  f.routes.set(ROOT,rootOf(f.sources));
  for(const kind of ['git','cache'])for(const invalid of [
    {...s,category:undefined},{...s,description:undefined},{...s,status:undefined},
    {...s,url:raw,id:hash(raw)}
  ]){
    f.cache.clear();f.calls.length=0;f.routes.set(ROOT,rootOf(f.sources));
    f.routes.set('/api/public-sources',site([invalid],kind,at));
    const a=await f.open(0);
    assert.equal(a.source.id,s.id);assert.equal(a.source.stale,undefined);
    assert.deepEqual(f.calls,['/api/public-sources',ROOT,s.url]);
    f.cache.clear();f.calls.length=0;f.routes.delete(ROOT);
    const rejected=await f.open(0);assert.match(rejected.error.message,/撤回/);
    assert.deepEqual(f.calls,['/api/public-sources',ROOT]);
  }
});


test('live default catalog tries only a verified active official alternative, not private or community',async()=>{
  const f=fixture(['Mirror','Community','Private'],{canonical:true});
  f.sources[0].kind='official';
  f.routes.set('/api/public-sources',site(f.sources.slice(0,2)));
  f.routes.set(BUILTIN,f.routes.get(f.sources[1].url));
  const local={subscriptions:async()=>[{...f.sources[2],kind:'official',autoFallback:true}],books:async()=>[{id:'my-copy',local:true}]};
  const fresh={liveOnly:true};
  const first=await f.open(null,local,fresh);
  assert.equal(first.source.url,BUILTIN);
  assert.equal((await first.request('books')).books[1].title,'Community');
  // Existing stale public cache is not a live source. The alternative has
  // independent origin and identity even when its title and ID coincide.
  f.calls.length=0;f.routes.delete(BUILTIN);
  const backup=await f.open(null,local,fresh),results=(await backup.request('books')).books;
  assert.equal(backup.error,null);assert.equal(backup.source.url,f.sources[0].url);
  assert.equal(results[0].id,'my-copy');assert.equal(results[1].title,'Mirror');
  assert.notEqual(results[1].id,(await first.request('books')).books[1].id);
  assert.deepEqual(f.calls,['/api/public-sources',BUILTIN,MIRROR,f.sources[0].url]);
  f.calls.length=0;f.routes.delete(f.sources[0].url);
  const unavailable=await f.open(null,local,fresh);
  assert.ok(unavailable.error);assert.deepEqual(JSON.parse(JSON.stringify((await unavailable.request('books')).books)),[{id:'my-copy',local:true}]);
  assert.deepEqual(f.calls,['/api/public-sources',BUILTIN,MIRROR,f.sources[0].url]);
  // Non-default explicit/manual use keeps its established offline catalog.
  const previous=await f.open(0,local);
  assert.equal((await previous.request('books')).books[1].title,'Mirror');
});
test('live default valid empty is authoritative and revoked cached official never returns',async()=>{
  const f=fixture(['Mirror'],{canonical:true});f.sources[0].kind='official';
  f.routes.set('/api/public-sources',site(f.sources));
  f.routes.set(BUILTIN,encode({schema:1,books:[]}));
  const empty=await f.open(null,null,{liveOnly:true});
  assert.equal(empty.error,null);assert.equal((await empty.request('books')).books.length,0);
  assert.deepEqual(f.calls,['/api/public-sources',BUILTIN]);
  f.calls.length=0;f.routes.delete(BUILTIN);f.routes.set('/api/public-sources',site([]));
  const mirrorCatalog=Buffer.from(encode({schema:1,books:[]}));
  f.routes.set(MIRROR,encode({type:'file',encoding:'base64',size:mirrorCatalog.length,content:mirrorCatalog.toString('base64')}));
  const mirror=await f.open(null,null,{liveOnly:true});
  assert.equal(mirror.error,null);assert.equal((await mirror.request('books')).books.length,0);
  assert.deepEqual(f.calls,['/api/public-sources',BUILTIN,MIRROR]);
  f.calls.length=0;f.routes.delete(MIRROR);
  const failed=await f.open(null,null,{liveOnly:true});
  assert.ok(failed.error);assert.equal((await failed.request('books')).books.length,0);
  assert.deepEqual(f.calls,['/api/public-sources',BUILTIN,MIRROR]);
  // An unavailable registry may retain stale discovery data for manual use,
  // but not resurrect it as an automatic live backup.
  f.routes.set('/api/public-sources',site(f.sources));
  await f.open(0);
  f.calls.length=0;f.routes.delete('/api/public-sources');f.routes.delete(ROOT);
  const stale=await f.open(null,null,{liveOnly:true});
  assert.ok(stale.error);assert.equal((await stale.request('books')).books.length,0);
  assert.deepEqual(f.calls,['/api/public-sources',ROOT,BUILTIN,MIRROR]);
});

test('SHA-256 fallback matches standard and native digest for empty, abc, multi-block, binary and offset views',async()=>{
  const enc=new TextEncoder(), known=[
    [enc.encode(''),'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'],
    [enc.encode('abc'),'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'],
    [enc.encode('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq'),'248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1'],
    [enc.encode('a'.repeat(1000000)),'cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0'],
    [Uint8Array.from([0,255,34,128]),'29958699d0dcfdae0e7cf3110ed9ce548d7932705a28d0c4b278ad6274eee832']
  ];
  for(const [input,expected] of known){
    const actual=await vm.runInNewContext(shaCode+';sha256(input)',{input,crypto:{}});
    assert.equal(actual,expected);assert.equal(actual,hash(input));
  }
  for(const n of [55,56,63,64,65,119,120,127,128,4097]){
    const bytes=Uint8Array.from({length:n+3},(_,i)=>(i*53+n)%256),input=bytes.subarray(1,n+1);
    const actual=await vm.runInNewContext(shaCode+';sha256(input)',{input,crypto:{}});
    const native=await vm.runInNewContext(shaCode+';sha256(input)',{input,crypto:webcrypto});
    assert.equal(actual,native);assert.equal(actual,hash(input));
  }
});
test('no WebCrypto still validates identity, manifest and chapter hashes in the reader',async()=>{
  const f=fixture(['A'],{canonical:true});
  const a=await f.open(0,null,{forceSoftware:true});
  const id=(await a.request('books')).books[0].id;
  assert.equal((await a.request('book/'+id+'/chapter/C001?edition=V1'))[0].translated,'A');
  const key=[...f.routes.keys()].find(k=>decodeURI(k).endsWith('/V1/C001.json'));
  assert.ok(key);f.routes.set(key,'{}');
  const b=await f.open(0,null,{forceSoftware:true});
  await assert.rejects(()=>b.request('book/'+id+'/chapter/C001?edition=V1'),/校验/);
});

test('automatic live catalog probes are bounded to eight seconds, ordinary files keep their normal timeout',async()=>{
  const f=fixture(['Mirror'],{canonical:true});
  f.sources[0].kind='official';
  f.routes.set('/api/public-sources',site(f.sources));
  const live=await f.open(null,null,{liveOnly:true});
  assert.equal(live.source.url,f.sources[0].url);
  assert.equal(f.timers[0],10000);  // registry trust policy unchanged
  const catalogProbes=f.timers.length;
  assert.equal(catalogProbes,4);  // registry + canonical + Gitee + approved fallback
  assert.ok(f.timers.slice(1).every(ms=>ms>0&&ms<=8000));
  const id=(await live.request('books')).books[0].id;
  await live.request('book/'+id+'/chapter/C001?edition=V1');
  assert.ok(f.timers.slice(catalogProbes).length>0&&f.timers.slice(catalogProbes).every(ms=>ms===30000));
  f.timers.length=0;
  await f.open(0);
  assert.deepEqual(f.timers,[10000,30000]); // established explicit/manual behavior
});


const privateCode=shaCode+'\n'+fs.readFileSync(path.join(__dirname,'../web/browser-library.js'),'utf8')
  .replaceAll('export async function ','async function ')
  .replace("import {sha256 as sha} from './sha256.js?v=1';",'const sha=sha256;');
const privateFixture=(script,values={})=>vm.runInNewContext(privateCode+';'+script,{TextEncoder,TextDecoder,Map,Set,Uint8Array,ArrayBuffer,crypto:webcrypto,...values});
const plainJSON=value=>JSON.parse(JSON.stringify(value));
test('preparation preserves a validated chapter order and prefers complete unique original orders',async()=>{
  const input=new Map(),enc=new TextEncoder(),add=(id,order)=>input.set('数据/原文/'+id+'.json',enc.encode(encode({
    ...(order===undefined?{}:{order}),blocks:[{id:id+'-p1',kind:'paragraph',text:'Hello'}]
  })));
  add('C010');add('C020');
  const ordered=['C020','C010'];
  const prepared=await privateFixture('prepare("book",{},input,ordered)',{input,ordered});
  assert.deepEqual(plainJSON(prepared.record.manifest.chapters),ordered);
  assert.equal(prepared.record.summary.start,'C020');
  await assert.rejects(()=>privateFixture('prepare("book",{},input,ordered)',{input,ordered:['C020','C020']}),/章节清单/);
  await assert.rejects(()=>privateFixture('prepare("book",{},input,ordered)',{input,ordered:['C020']}),/章节清单/);
  add('C010',2);add('C020',1);
  const raw=await privateFixture('prepare("book",{},input,ordered)',{input,ordered:['C010','C020']});
  assert.deepEqual(plainJSON(raw.record.manifest.chapters),ordered);
  assert.equal(raw.record.summary.start,'C020');
  add('C010',1); // Duplicate original order: retain a complete manifest order.
  const duplicate=await privateFixture('prepare("book",{},input,ordered)',{input,ordered});
  assert.deepEqual(plainJSON(duplicate.record.manifest.chapters),ordered);
  const fallback=await privateFixture('prepare("book",{},input)',{input});
  assert.deepEqual(plainJSON(fallback.record.manifest.chapters),['C010','C020']);
});
test('public acquisition passes the validated manifest order into private storage',async()=>{
  const f=fixture(['A']),source=f.sources[0],endpoint=p=>new URL(p,source.url).href;
  const manifestPath=endpoint('书/manifest.json'),m=JSON.parse(f.routes.get(manifestPath));
  const chapterPath='数据/原文/C020.json',contents=encode([{id:'B2',kind:'paragraph',text:'another chapter'}]);
  f.routes.set(endpoint('书/'+chapterPath),contents);
  m.chapters=['C020','C001'];m.files.push({path:chapterPath,sha256:hash(contents),bytes:Buffer.byteLength(contents)});
  m.bytes+=Buffer.byteLength(contents);const manifest=encode(m);f.routes.set(manifestPath,manifest);
  const catalog=JSON.parse(f.routes.get(source.url));catalog.books[0].bytes=m.bytes;catalog.books[0].locator.sha256=hash(manifest);
  f.routes.set(source.url,encode(catalog));
  let saved;
  const local={subscriptions:async()=>[],books:async()=>[],captureDestination:()=>({handle:{},epoch:0}),
    directoryStatus:async()=>({permission:'granted'}),saveBook:async args=>{saved=args;return args.summary}};
  const reader=await f.open(0,local),id=(await reader.request('books')).books[0].id;
  await reader.save(id);
  assert.deepEqual(plainJSON(saved.chapters),['C020','C001']);
});

test('single-page book ZIP preserves source metadata and UTF-8 text through import',async()=>{
  const enc=new TextEncoder(),input=new Map([
    ['数据/项目.json',enc.encode(JSON.stringify({title:'山水',source_revision:123}))],
    ['数据/原文/C001.json',enc.encode(JSON.stringify([{id:'C001-B0001',kind:'paragraph',text:'山水'}]))]
  ]);
  const file=await privateFixture('portableBook({id:"demo",summary:{},files:input})',{input,Blob,DataView});
  const files=await privateFixture('unzip(file)',{file,DataView});
  assert.ok(files.has('manifest.json'));
  for(const [name,content] of input)assert.deepEqual(files.get(name),content);
});

test('malformed optional proxy catalog falls back to canonical GitHub and only validated cache is reused',async()=>{
  const f=fixture(['A'],{canonical:true});
  const source={id:hash(BUILTIN),url:BUILTIN,name:'official',kind:'official',transport_url:'/api/public-library/catalog.json'};
  f.routes.set('/api/public-sources',site([source]));
  const canonical=f.routes.get(f.sources[0].url),invalid=JSON.stringify({schema:1,books:[{id:'invalid'}]});
  const proxy='https://reader.example/api/public-library/catalog.json';
  f.routes.set(proxy,invalid);
  f.routes.set(BUILTIN,canonical);
  const live=await f.open(null,null,{liveOnly:true});
  const rows=(await live.request('books')).books;
  assert.equal(live.error,null);
  assert.equal(rows[0].title,'A');
  assert.equal(rows[0].id,'r'+hash(source.id+':same'));
  assert.deepEqual(f.calls,['/api/public-sources',proxy,BUILTIN]);
  assert.equal(f.cache.get('obl.catalog.v1.'+source.id),canonical);
  f.routes.set(BUILTIN,invalid);
  const stale=await f.open(null);
  assert.equal((await stale.request('books')).books[0].id,rows[0].id);
  assert.equal(f.cache.get('obl.catalog.v1.'+source.id),canonical);
  const unavailable=await f.open(null,null,{liveOnly:true});
  assert.ok(unavailable.error);
  assert.equal((await unavailable.request('books')).books.length,0);
});

test('a missing heading uses the chapter title, null text is allowed only for notes',async()=>{
  for(const kind of ['note','paragraph']){
    const blocks={title:'Opening',blocks:[{id:'B1',kind:'paragraph',text:'Hello'},{id:'N1',kind,text:null},{id:'L1',kind:'list',texts:{es:'Uno'}},{id:'L2',kind:'list',texts:{es:'Uno',en:'One'}}]};
    const shelf=await fixture(['A'],{blocks}).open();
    const id=(await shelf.request('books')).books[0].id;
    const path='book/'+id;
    const chapter=shelf.request(path+'/chapter/C001?edition=V1');
    if(kind==='paragraph'){await assert.rejects(chapter);continue}
    assert.deepEqual(Array.from(await chapter,b=>b.text),['Hello','','Uno','']);
    assert.equal((await shelf.request(path)).toc[0].title,'Opening');
  }
});

test('nested edition paths keep two Chinese editions and Japanese distinct',async()=>{
  const api=await fixture(['中文']).open();
  const id=(await api.request('books')).books[0].id;
  for(const [edition,text] of [['V1','中文'],['V2',''],['JA','こんにちは']]){
    const rows=await api.request('book/'+id+'/chapter/C001?edition='+edition);
    assert.equal(rows[0].translated,text);
  }
});
