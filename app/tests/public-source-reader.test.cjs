const test=require('node:test'), assert=require('node:assert/strict'), fs=require('node:fs'),path=require('node:path');
const {createHash,webcrypto}=require('node:crypto'),vm=require('node:vm');
const code=fs.readFileSync(path.join(__dirname,'../web/public-source-reader.js'),'utf8').replaceAll('export async function ','async function ');
const hash=x=>createHash('sha256').update(x).digest('hex'), encode=JSON.stringify;
function fixture(books,{blocks,catalogFields={}}={}){
  const routes=new Map(),calls=[],sources=[];
  for(const [i,title] of books.entries()){
    const url='https://source'+i+'.example/目录/catalog.json',id=hash(url);sources.push({id,url,name:title,kind:'community'});
    const content={'数据/原文/C001.json':blocks??[{id:'B1',kind:'paragraph',text:'hello'}],'数据/V1/C001.json':{B1:title},'数据/V2/C001.json':{B1:''},'数据/JA/C001.json':{B1:'こんにちは'},'数据/参考/版本继承/V2.json':{},'数据/项目.json':{edition_languages:{V1:'zh',V2:'zh',JA:'ja'}}};
    const endpoint=p=>new URL(p,url).href,files=Object.entries(content).map(([p,d])=>{
      const t=encode(d);routes.set(endpoint('书/'+p),t);return {path:p,sha256:hash(t),bytes:Buffer.byteLength(t)};
    }),bytes=files.reduce((n,f)=>n+f.bytes,0),manifest=encode({schema:1,id:'same',edition:'V1',chapters:['C001'],files,bytes});
    routes.set(endpoint('书/manifest.json'),manifest);
    routes.set(url,encode({schema:1,books:[{id:'same',title,path:'书',edition:'V1',edition_languages:{V1:'zh',V2:'zh',JA:'ja'},...catalogFields,bytes,locator:{kind:'repo-relative',manifest:'书/manifest.json',sha256:hash(manifest)}}]}));
  }
  routes.set('/api/public-sources',encode(sources));
  return {sources,routes,calls,open(i=0){
    function node(tag){return {tag,children:[],replaceChildren(){this.children=[]},append(...children){this.children.push(...children)}}}
    const pick=node('select'),loc={search:i==null?'':'?source='+sources[i].id};
    this.lastPicker=pick;
    const context={URL,URLSearchParams,TextEncoder,TextDecoder,AbortController,setTimeout,clearTimeout,crypto:webcrypto,BookLanguages:{code:x=>x||''},location:loc,
      document:{querySelector:()=>pick,createElement:node},fetch:async (u,opts)=>{calls.push(u);assert.equal(opts.credentials,'omit');assert.equal(opts.redirect,'error');
        if(!routes.has(u))throw Error('unexpected request '+u);return new Response(routes.get(u))}};
    return vm.runInNewContext(code+';openPublicShelf()',context);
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
