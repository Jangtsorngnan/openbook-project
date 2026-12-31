const fs=require('fs'),vm=require('vm'),cp=require('child_process'),{performance}=require('perf_hooks'),{createHash,webcrypto}=require('crypto'),assert=require('assert/strict');
const ref=process.argv[2]||'0f0a9e4811e6044c226726fabc06fa86984eab97';
const base=cp.execFileSync('git',['show',ref+':app/web/public-source-reader.js'],{encoding:'utf8'}),newCode=fs.readFileSync('app/web/public-source-reader.js','utf8');
const shaCode=fs.readFileSync('app/web/sha256.js','utf8').replaceAll('export async function ','async function ');
const hash=b=>createHash('sha256').update(b).digest('hex');
const enc=o=>Buffer.from(JSON.stringify(o));
const count=8000, rows=Array.from({length:count},(_,i)=>({id:'book-'+i,path:'OpenBook-'+i,title:'测试书 '+i,author:'作者',edition:'V1',bytes:10,tags:['哲学','文学'],locator:{kind:'repo-relative',manifest:'OpenBook-'+i+'/manifest.json',sha256:'a'.repeat(64)}}));
const catalog=enc({schema:1,books:rows});assert(catalog.length<4*1024*1024);
const chapters=Array.from({length:1200},(_,i)=>'C'+String(i+1).padStart(4,'0'));
const files=new Map();for(const c of chapters){files.set('数据/原文/'+c+'.json',enc([{id:'B1',kind:'paragraph',text:c}]));files.set('数据/译文/zh/V1/'+c+'.json',enc({B1:'译文'+c}));}
files.set('数据/项目.json',enc({start:chapters.at(-1),edition_languages:{V1:'zh'}}));
const manifests=[...files].map(([path,b])=>({path,bytes:b.length,sha256:hash(b)}));const bytes=manifests.reduce((a,b)=>a+b.bytes,0),m={id:'book',schema:1,edition:'V1',chapters,files:manifests,bytes};
const source={id:'a'.repeat(64),url:'https://example.invalid/catalog.json',kind:'custom'};
const ctx=code=>{const c=vm.createContext({URL,URLSearchParams,TextEncoder,TextDecoder,AbortController,atob,setTimeout,clearTimeout,crypto:webcrypto,BookLanguages:{code:x=>x||''},location:{origin:'https://reader.example'},fetch:async()=>new Response(catalog),localStorage:{setItem:()=>{},getItem:()=>null},source,m,b:{id:'book',bytes},files,Uint8Array});
vm.runInContext(shaCode+'\n'+code.replaceAll('export async function ','async function ').replace("import {sha256 as sha} from './sha256.js?v=1';",'const sha=sha256;')+'\n;globalThis.runCatalog=()=>catalog(source,{liveOnly:true});globalThis.runBook=()=>openBook(source,b,{}, {m,bytes:path=>files.get(path)});',c);return c;};
const a=ctx(base),b=ctx(newCode);
async function check(c){let r=await c.runCatalog();assert.equal(r.length,8000);assert.equal(r.at(-1).id,'book-7999');let book=await c.runBook();assert.equal(book.info.toc.length,1200);assert.equal(book.info.start,chapters.at(-1));assert.deepEqual([...book.info.editions],['V1']);assert.equal((await book.chapter(chapters.at(-1),'V1'))[0].translated,'译文'+chapters.at(-1));await assert.rejects(()=>book.chapter('not-present','V1'));}
(async()=>{await check(a);await check(b);for(const key of ['runCatalog','runBook']){for(let i=0;i<5;i++){await a[key]();await b[key]()}const results={A:[],B:[]};for(let i=0;i<12;i++)for(const tag of ['A','B','B','A']){const c=tag==='A'?a:b;const t=performance.now();await c[key]();results[tag].push(performance.now()-t)};const stat=v=>{v.sort((a,b)=>a-b);return {min:v[0],p50:v[Math.floor(v.length*.5)],p95:v[Math.floor(v.length*.95)],max:v.at(-1)}};console.log(key,JSON.stringify({baseline:stat(results.A),optimized:stat(results.B),rounds:results.A.length}))}console.log({node:process.version,catalogBytes:catalog.length,chapters:chapters.length,manifestFiles:manifests.length})})().catch(e=>{console.error(e);process.exit(1)})
