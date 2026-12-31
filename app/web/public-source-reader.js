// Read-only adapter for the existing shelf and reader. No site writes, credentials
// or server-side forwarding. A source is selected by its registered id, never by
// a URL from a link. One page lifetime owns one source and its validated data.
const MiB=1024*1024, digestPattern=/^[a-f0-9]{64}$/, chapterId=/^[\p{L}\p{N}_-]+$/u;
const valid=(condition,message='公开书库数据格式无效')=>{if(!condition)throw Error(message)};
const plain=v=>v!==null&&typeof v==='object'&&!Array.isArray(v);
const size=(v,max)=>Number.isSafeInteger(v)&&v>=0&&v<=max;
const enc=new TextEncoder(), utf8=new TextDecoder('utf-8',{fatal:true});
import {sha256 as sha} from './sha256.js?v=1';
const safePart=p=>typeof p==='string'&&p.length>0&&enc.encode(p).length<=180&&!p.startsWith('.')&&!/[. ]$/.test(p)&&!/[\u0000-\u001f\u007f<>:"\\|?*%#/]/.test(p);
const safePath=p=>typeof p==='string'&&enc.encode(p).length<=600&&p.split('/').length<=12&&p.split('/').every(safePart);
const here=(base,path)=>{valid(safePath(path));return new URL(path.split('/').map(encodeURIComponent).join('/'),base).href};
const json=b=>JSON.parse(utf8.decode(b));
async function read(url,limit,expected,options={}){
  const controller=new AbortController(), timer=setTimeout(()=>controller.abort(),options.timeout??30000);
  try{
    const response=await fetch(url,{credentials:'omit',redirect:'error',referrerPolicy:'no-referrer',cache:'no-store',signal:controller.signal});
    valid(response.ok,'书库暂时不可用，请换源或重试');
    options.headers?.(response.headers);
    valid(Number(response.headers.get('content-length')||0)<=limit,'书库文件过大');
    const reader=response.body.getReader(), chunks=[];let length=0;
    while(true){const {value,done}=await reader.read();if(done)break;length+=value.length;
      if(length>limit){await reader.cancel();throw Error('书库文件过大')}chunks.push(value)}
    const out=new Uint8Array(length);let at=0;for(const part of chunks){out.set(part,at);at+=part.length}
    valid(!expected||await sha(out)===expected,'书稿校验失败，请刷新目录后重试');return out;
  }finally{clearTimeout(timer)}
}
function entries(data){
  valid(data?.schema===1&&Array.isArray(data.books)&&data.books.length<=10000);
  const ids=new Set(),paths=new Set();
  for(const b of data.books){
    valid(plain(b)&&typeof b.id==='string'&&/^[a-zA-Z0-9_.-]{1,120}$/.test(b.id)&&!['.','..'].includes(b.id)&&!ids.has(b.id)&&safePath(b.path)&&!paths.has(b.path.toLowerCase())&&typeof b.title==='string'&&b.title.trim()&&b.title.length<=480);
    valid(b.locator?.kind==='repo-relative'&&b.locator.manifest===b.path+'/manifest.json'&&digestPattern.test(b.locator.sha256)&&size(b.bytes,160*MiB));
    ids.add(b.id);paths.add(b.path.toLowerCase());
  }
  return data.books;
}
function filesFor(m,b){
  valid(m?.schema===1&&m.id===b.id&&m.bytes===b.bytes&&safePart(m.edition)&&Array.isArray(m.chapters)&&m.chapters.length>0&&m.chapters.length<=2500&&Array.isArray(m.files)&&m.files.length<=2500);
  const files=new Map(),seen=new Set();let total=0;
  for(const f of m.files){valid(plain(f)&&safePath(f.path)&&f.path.startsWith('数据/')&&size(f.bytes,32*MiB)&&digestPattern.test(f.sha256)&&!seen.has(f.path.toLowerCase()));
    total+=f.bytes;files.set(f.path,f);seen.add(f.path.toLowerCase())}
  valid(total===m.bytes);seen.clear();
  for(const c of m.chapters){valid(safePart(c)&&chapterId.test(c)&&!seen.has(c.toLowerCase())&&files.has('数据/原文/'+c+'.json'));seen.add(c.toLowerCase())}
  return files;
}
const mapOf=v=>{valid(plain(v)&&Object.values(v).every(s=>typeof s==='string'));return v};
const languageTag=v=>typeof v==='string'&&v.length<=64?v.trim():'';
const languageMap=v=>Object.fromEntries(plain(v)?Object.entries(v).filter(([k,x])=>safePart(k)&&!reserved.has(k)&&languageTag(x)).map(([k,x])=>[k,languageTag(x)]):[]);
const languageList=v=>Array.isArray(v)?[...new Set(v.map(languageTag).filter(Boolean))]:[];
const raster={'png':'image/png','jpg':'image/jpeg','jpeg':'image/jpeg','gif':'image/gif','webp':'image/webp'};
const previewType=path=>{
  const match=typeof path==='string'&&/^数据\/资源\/封面\.(svg|png|jpe?g|webp)$/.exec(path);
  return match&&(match[1]==='svg'?'image/svg+xml':raster[match[1]]);
};
const reserved=new Set(['译文','原文','参考','资源','术语','__proto__','constructor','prototype']);
async function openBook(source,b,summary,local){
  const m=local?.m||json(await sourceRead(source,b.locator.manifest,MiB,b.locator.sha256));
  const direct=local?.readFile,files=direct?null:filesFor(m,b);
  const temp=new Map(),images=new Map(),chapters=new Map(),editions=new Set([m.edition]),chapterIds=new Set(m.chapters);
  const folders=new Map();
  function register(id,lang){
    valid(safePart(id)&&!reserved.has(id)&&(typeof lang==='string'&&lang.length<=35&&/^[a-z]{2,3}(?:-[a-z0-9]{2,8})*$/.test(lang)));
    valid(!folders.has(id)||folders.get(id)===lang,'译本 ID 重复');
    folders.set(id,lang);editions.add(id);
  }
  if(direct){
    for(const [id,lang] of Object.entries(m.editionFolders||{}))register(id,lang);
  }else for(const f of files.keys()){
    const parts=f.split('/'),file=parts.at(-1);
    if(!file.endsWith('.json')||!chapterIds.has(file.slice(0,-5)))continue;
    if(parts.length===5&&parts[1]==='译文')register(parts[3],parts[2]);
  }
  valid(!reserved.has(m.edition));
  async function bytes(path){
    if(direct)return direct(path);
    const f=files.get(path);valid(f);
    const data=local?await local.bytes(path):await sourceRead(source,b.path+'/'+path,f.bytes,f.sha256);valid(data.length===f.bytes&&(!local||await sha(data)===f.sha256),'书稿文件不完整');return data;
  }
  async function get(path){
    if(!temp.has(path))temp.set(path,bytes(path).then(data=>data===null?null:json(data)).catch(e=>{temp.delete(path);throw e}));
    return temp.get(path);
  }
  const projectPath='数据/项目.json';
  const project=(direct||files.has(projectPath)?await get(projectPath):null)||{};
  valid(plain(project));const langs=languageMap(plain(project.edition_languages)?project.edition_languages:m.edition_languages);
  for(const [id,lang] of folders)if(lang)langs[id]=lang;
  const language=e=>BookLanguages.code(Object.hasOwn(langs,e)?langs[e]:languageTag(project.target_language));
  const chain=async e=>{
    const n=/^V(\d+)$/.exec(e),path='数据/参考/版本继承/'+e+'.json';
    if(!n||(direct?await direct(path):files.has(path)))return [e];
    return [e,...[...editions].filter(k=>/^V\d+$/.test(k)&&+k.slice(1)<+n[1]&&language(k)===language(e)).sort((a,b)=>+b.slice(1)-+a.slice(1))];
  };
  Object.assign(summary,{editions:[...editions],edition_languages:langs,start:m.chapters[0],edition:m.edition});
  const titles=new Map();
  if(Array.isArray(project.toc))for(const row of project.toc){
    if(typeof row?.title==='string'&&row.title.trim())titles.set(row.id,row.title.trim().slice(0,110));
  }
  const info={...summary,description:project.description,source_edition:project.source_edition,edition_metadata:project.edition_metadata,reference_editions:project.reference_editions,edition:m.edition,editions:[...editions],edition_languages:langs,start:chapterIds.has(project.start)?project.start:m.chapters[0],toc:m.chapters.map((id,i)=>({id,title:titles.get(id)||'第 '+(i+1)+' 章'}))};
  async function chapter(code,edition){
    valid(chapterIds.has(code)&&editions.has(edition));
    const original=await get('数据/原文/'+code+'.json'), blocks=Array.isArray(original)?original:original?.blocks;
    valid(Array.isArray(blocks)&&blocks.length>0);
    const translation=Object.create(null),ids=new Set();
    for(const v of await chain(edition)){
      const lang=folders.get(v);if(!lang)continue;
      const path='数据/译文/'+lang+'/'+v+'/'+code+'.json';
      const map=direct||files.has(path)?await get(path):null;if(!map)continue;
      for(const [id,s] of Object.entries(mapOf(map)))if(!translation[id]?.trim())translation[id]=s;
    }
    const out=[];
    for(const block of blocks){
      valid(plain(block)&&typeof block.id==='string'&&/^[\p{L}\p{N}_:.\-]{1,200}$/u.test(block.id)&&!ids.has(block.id));ids.add(block.id);
      valid(['heading','paragraph','quote','list','table','caption','note','gap','figure'].includes(block.kind));
      valid(block.text===undefined||typeof block.text==='string'||(block.kind==='note'&&block.text===null));valid(block.kind!=='heading'||block.level===undefined||(Number.isInteger(block.level)&&block.level>=1&&block.level<=6));
      let text=block.text||'';
      if(!text.trim()&&plain(block.texts)){
        const originals=Object.values(block.texts).filter(v=>typeof v==='string'&&v.trim());
        if(originals.length===1)text=originals[0];
      }
      const row={id:block.id,kind:block.kind,level:block.level,text,translated:translation[block.id]||''};
      if(block.kind==='figure'){
        const path=String(block.asset??block.file??'').replace(/^\.\//,'');
        const ext=path.split('.').pop().toLowerCase();
        if(path.startsWith('数据/资源/')&&safePath(path)&&(direct||files.has(path))&&Object.hasOwn(raster,ext)){
          if(!images.has(path)){
            const data=await bytes(path);
            if(data){
              const blob=new Blob([data],{type:raster[ext]});
              const bitmap=await createImageBitmap(blob).catch(()=>null);valid(bitmap,'书稿插图无法读取');
              bitmap.close();images.set(path,URL.createObjectURL(blob));
            }
          }
          if(images.has(path)){row.image=path;row.publicImageUrl=images.get(path);}
        }
      }
      out.push(row);
    }
    valid(out.some(x=>x.kind!=='gap'&&(x.text.trim()||x.publicImageUrl)),'书稿章节没有可读正文或插图');
    const title=out.find(x=>x.kind==='heading');
    const fallback=title?.translated?.trim()||title?.text?.trim()||(typeof original?.title==='string'?original.title.trim():'');
    if(fallback&&!titles.has(code))info.toc.find(x=>x.id===code).title=fallback.slice(0,110);
    return out;
  }
  return {info,chapter:(c,e)=>{const k=JSON.stringify([c,e]);if(!chapters.has(k))chapters.set(k,chapter(c,e).catch(x=>{chapters.delete(k);throw x}));return chapters.get(k)},close(){for(const u of images.values())URL.revokeObjectURL(u)}};
}
const officialUrl='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json';
const officialRegistryUrl='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/sources.json';
const officialMirrorUrl='https://gitee.com/bywms233_admin/openbook-public-library/raw/main/catalog.json';
const officialMirrorContents='https://gitee.com/api/v5/repos/bywms233_admin/openbook-public-library/contents/';
const registryCacheKey='obl.publicRegistry.v1',registryLimit=64*1024,registryMax=31;
async function defaultSource(){
  return {id:await sha(enc.encode(officialUrl)),name:'官方 GitHub',url:officialUrl,kind:'official'};
}
export async function officialSources(){
  return [await defaultSource(),{id:await sha(enc.encode(officialMirrorUrl)),name:'官方 Gitee',url:officialMirrorUrl,kind:'official',description:'官方公版书库的 Gitee 镜像'}];
}
async function sourceRead(source,path,limit,expected,decode=bytes=>bytes,{deadline}={}){
  // Bound only live catalog probes; book files retain their normal timeout.
  const requestOptions=()=>{
    if(deadline===undefined)return {};
    const remaining=deadline-Date.now();
    valid(remaining>0,'公共书库回退已超时，请重试');
    return {timeout:Math.min(8000,remaining)};
  };
  // A stale registration is useful for browsing its previously validated
  // catalog, not for initiating new remote traffic from an unverified source.
  valid(!source.stale||source.url===officialUrl,'登记目录离线，仅显示已缓存书目和已下载副本；重新联网或主动私人订阅后再获取');
  if(source.kind==='official'&&source.url===officialMirrorUrl){
    // Raw Gitee URLs redirect to a signed CDN that does not expose CORS.
    const contents=new URL(here(officialMirrorContents,path));
    contents.searchParams.set('ref','main');
    const file=json(await read(contents.href,2*limit+8192,undefined,requestOptions()));
    valid(file?.type==='file'&&file.encoding==='base64'&&size(file.size,limit)&&typeof file.content==='string','Gitee 镜像文件不可用');
    const bytes=Uint8Array.from(atob(file.content),c=>c.charCodeAt(0));
    valid(bytes.length===file.size&&(!expected||await sha(bytes)===expected),'Gitee 镜像文件校验失败');
    return decode(bytes);
  }
  const direct=path==='catalog.json'?source.url:here(source.url,path);
  if(source.kind==='official'&&source.url===officialUrl&&source.transport_url){
    const proxy=new URL(source.transport_url,location.origin);
    if(proxy.origin===location.origin&&proxy.pathname==='/api/public-library/catalog.json'){
      try{const bytes=await read(path==='catalog.json'?proxy.href:here(proxy.href,path),limit,expected,requestOptions());return decode(bytes)}
      catch{/* A failed optional transport must never change canonical source identity. */}
    }
  }
  const bytes=await read(direct,limit,expected,requestOptions());return decode(bytes);
}
async function catalog(source,{liveOnly=false,deadline}={}){
  const key='obl.catalog.v1.'+source.id;
  try {
    // Decode and validate inside each transport attempt, so a malformed proxy
    // still falls back to GitHub without parsing the accepted catalog twice.
    const data=await sourceRead(source,'catalog.json',4*MiB,undefined,bytes=>{const data=json(bytes);entries(data);return data},{deadline:liveOnly?deadline:undefined});
    try{localStorage.setItem(key,JSON.stringify(data))}catch{}
    return data.books;
  }catch(error){
    if(liveOnly)throw error;
    try{return entries(JSON.parse(localStorage.getItem(key)))}catch{throw error}
  }
}
function validSource(s){
  try{const u=new URL(s.url);return (s.status===undefined||s.status==='active')&&digestPattern.test(s.id)&&['community','official','custom'].includes(s.kind)&&u.protocol==='https:'&&!u.username&&!u.password&&!u.search&&!u.hash&&u.pathname.endsWith('/catalog.json')}
  catch{return false}
}
// The Git index is a small, fixed-origin list of additional approved sources,
// never a list of books or arbitrary transport proxies. Keep the legacy site
// array API readable, but strictly validate the new versioned root contract.
function boundedText(v,limit,required=false){
  return typeof v==='string'&&[...v].length<=limit&&!/[\u0000-\u001f\u007f]/u.test(v)&&(!required||v.trim().length>0);
}
function canonicalRegistryUrl(raw){
  try{
    if(typeof raw!=='string'||raw.length>1024||raw.includes('\\'))return false;
    const u=new URL(raw);
    if(u.href!==raw||u.protocol!=='https:'||u.username||u.password||u.search||u.hash||!u.pathname.endsWith('/catalog.json'))return false;
    if(u.hostname==='raw.githubusercontent.com'){
      const parts=u.pathname.split('/');
      if(parts.length>=5&&(parts[1]!==parts[1].toLowerCase()||parts[2]!==parts[2].toLowerCase()))return false;
    }
    return true;
  }catch{return false;}
}
async function verifiedRegistryRows(rows,{root=false,strictRootRows=false}={}){
  const builtin=await defaultSource();
  valid(Array.isArray(rows)&&rows.length<=(root?registryMax:registryMax+1),'登记来源数量无效');
  const ids=new Set(),out=[],strict=root||strictRootRows;
  for(const s of rows){
    valid(plain(s)&&['official','community'].includes(s.kind)&&digestPattern.test(s.id)&&!ids.has(s.id)
      &&boundedText(s.name,120,true)&&enc.encode(s.name.trim()).length<=120&&typeof s.url==='string'&&s.url.length<=1024
      &&(strict?boundedText(s.category,40)&&(boundedText(s.description,160)):(s.category===undefined||boundedText(s.category,40))&&(s.description===undefined||boundedText(s.description,160)))
      &&(strict?(['active','disabled'].includes(s.status)&&canonicalRegistryUrl(s.url)):(s.status===undefined||['active','disabled'].includes(s.status))&&validSource({...s,status:'active'}))
      &&s.id===await sha(enc.encode(s.url)),'登记来源格式或身份无效');
    ids.add(s.id);
    valid(s.id!==builtin.id||(!root&&(!strict||s.kind==='official')),'根索引不可覆盖内置公版书库');
    if(strict)valid(!/[\u0080-\u009f]/u.test(s.name+s.category+s.description),'登记来源包含控制字符');
    if(s.status==='disabled')continue;
    const item={id:s.id,name:s.name,url:s.url,kind:s.kind,category:s.category||'',description:s.description||'',status:'active'};
    if(!root&&s.id===builtin.id&&s.transport_url==='/api/public-library/catalog.json')item.transport_url=s.transport_url;
    out.push(item);
  }
  return out;
}
function probeTimeout(deadline,limit){
  if(deadline===undefined)return limit;
  const remaining=deadline-Date.now();valid(remaining>0,'公共书库回退已超时，请重试');return Math.min(limit,remaining);
}
async function gitRegistry(deadline){
  const data=json(await read(officialRegistryUrl,registryLimit,undefined,{timeout:probeTimeout(deadline,6000)}));
  valid(plain(data)&&data.schema===1&&boundedText(data.revision,120,true)&&safePart(data.revision),'登记根索引版本无效');
  return verifiedRegistryRows(data.sources,{root:true});
}
function keepRegistry(entries,at=Date.now()){
  try{localStorage.setItem(registryCacheKey,JSON.stringify({schema:1,at,entries}))}catch{}
}
async function cachedRegistry(){
  try{
    const raw=localStorage.getItem(registryCacheKey);
    valid(typeof raw==='string'&&enc.encode(raw).length<=registryLimit+1024);
    const value=JSON.parse(raw);
    valid(value?.schema===1&&Number.isSafeInteger(value.at)&&value.at>0&&value.at<=Date.now());
    return {entries:await verifiedRegistryRows(value.entries),at:value.at};
  }catch{return null}
}
async function sourceRegistry(local,deadline){
  const [fallback,mirror]=await officialSources();let results=null,serverCache=null;
  try{
    let origin='',cacheTime='';
    const rows=json(await read('/api/public-sources',registryLimit,undefined,{timeout:probeTimeout(deadline,10000),headers:h=>{
      origin=h.get('X-OpenBook-Registry')||'';cacheTime=h.get('X-OpenBook-Registry-Time')||'';
    }}));
    let entries;
    if(!origin){
      // Older servers supplied an unmarked array. Preserve its established
      // per-row tolerance while the new authoritative response is strict.
      valid(Array.isArray(rows)&&rows.length<=registryMax+1);
      entries=[];const seen=new Set();
      for(const row of rows)try{for(const s of await verifiedRegistryRows([row]))if(!seen.has(s.id)){entries.push(s);seen.add(s.id)}}catch{}
    }else entries=await verifiedRegistryRows(rows,{strictRootRows:origin==='git'||origin==='cache'});
    if(origin==='configured'||(!origin&&entries.length)){
      results=entries;keepRegistry(entries);
    }else if(origin==='git'||origin==='cache'){
      const stamp=/^\d+$/.test(cacheTime)?Number(cacheTime):0;
      const at=Number.isSafeInteger(stamp)&&stamp>0&&stamp<=Date.now()?stamp:null;
      serverCache={entries,at};
      // A Git result may be served from the backend's recent validated
      // snapshot. Preserve its actual fetch time, and never override a newer
      // local verification using an older snapshot.
      const saved=await cachedRegistry();
      if(origin==='git'&&at!==null&&(!saved||at>=saved.at)){
        results=entries;keepRegistry(entries,at);
      }
    }
    // 'builtin' means there is no authoritative configured/Git registration.
    // Unknown headers and empty/unparseable legacy responses are not authority.
  }catch{/* The site may be absent, malformed or unreachable. */}
  if(results===null){
    try{results=await gitRegistry(deadline);keepRegistry(results)}
    catch{
      const saved=await cachedRegistry();
      const cache=serverCache&&(!saved||(serverCache.at!==null&&serverCache.at>=saved.at))?serverCache:saved;
      if(cache===serverCache&&cache&&cache.at!==null)keepRegistry(cache.entries,cache.at);
      results=cache?cache.entries.map(s=>({...s,stale:true,cacheAt:cache.at})):[];
    }
  }
  return collectSources([fallback,mirror],results,local,deadline);
}
export async function siteSources(local){
  return collectSources(await officialSources(),(await cachedRegistry())?.entries||[],local,Date.now()+1500);
}
async function collectSources([fallback,mirror],results,local,deadline){
  const found=results.find(s=>s.id===fallback.id);
  if(found){
    // Even when a stale optional index is used, the builtin is always usable.
    Object.assign(found,fallback,{stale:false});
  }else results.unshift(fallback);
  results=[...results.filter(s=>s.id!==mirror.id)];
  results.splice(results.findIndex(s=>s.id===fallback.id)+1,0,mirror);
  // Only live entries approved in the public registry can be automatic backups.
  // A private subscription is never promoted, even if its data claims official.
  results=results.map(s=>({...s,autoFallback:s.kind==='official'&&!s.stale}));
  // A browser storage stall must not consume a live LAN source's probe budget.
  let subscriptions=[];
  if(local){
    if(deadline===undefined)subscriptions=await local.subscriptions();
    else try{
      let timer;
      try{subscriptions=await Promise.race([local.subscriptions(),new Promise(resolve=>{timer=setTimeout(()=>resolve([]),probeTimeout(deadline,1000))})]);}
      finally{clearTimeout(timer)}
    }catch{}
  }
  for(const s of subscriptions){
    if(!validSource(s)||s.id!==await sha(enc.encode(s.url)))continue;
    const index=results.findIndex(x=>x.id===s.id);
    if(index<0)results.push({...s,autoFallback:false});
    else if(results[index].stale&&s.kind==='custom')results[index]={...s,autoFallback:false};
  }
  return results;
}
const rewriteKey=(key,aliases)=>{
  return key.replace(/p[a-f0-9]{64}-[A-Za-z0-9_.-]{1,120}/g,old=>aliases.get(old)||old);
};
// Keep old persisted values intact as recovery history, and move active keys to
// the same source-derived identity Rust uses. Never overwrite an existing edit.
async function migrateIdentities(aliases){
  if(!aliases.size)return;
  try{
    const keys=Array.from({length:localStorage.length},(_,i)=>localStorage.key(i));
    for(const key of keys){
      if(!key||!(/^(obl\.|reader\.)/.test(key)))continue;
      const next=rewriteKey(key,aliases);if(next===key)continue;
      const value=localStorage.getItem(key), current=localStorage.getItem(next);
      if(current==null)localStorage.setItem(next,value);
      else if(next.startsWith('obl.edits.1.')){
        const previous=JSON.parse(value), recent=JSON.parse(current);
        if(Array.isArray(previous)&&Array.isArray(recent)){
          const ids=new Set(recent.map(row=>JSON.stringify([row.chapter,row.id])));
          localStorage.setItem(next,JSON.stringify([...recent,...previous.filter(row=>!ids.has(JSON.stringify([row.chapter,row.id])))]));
        }
      }
    }
    const favorites=JSON.parse(localStorage.getItem('obl.favorites')||'{}');let changed=false;
    for(const [old,id] of aliases)if(Object.hasOwn(favorites,old)){
      if(!Object.hasOwn(favorites,id))favorites[id]={...favorites[old],id};
      delete favorites[old];changed=true;
    }
    if(changed)localStorage.setItem('obl.favorites',JSON.stringify(favorites));
  }catch{}
  // Figure drafts use the same series key in an IndexedDB compound key.
  if(typeof indexedDB==='undefined')return;
  try{await new Promise((resolve,reject)=>{
    const req=indexedDB.open('obl.figures',1);
    req.onupgradeneeded=()=>req.result.createObjectStore('drafts');
    req.onerror=reject;req.onsuccess=()=>{
      const db=req.result,tx=db.transaction('drafts','readwrite'),store=tx.objectStore('drafts');
      const cursor=store.openCursor();cursor.onsuccess=()=>{
        const row=cursor.result;if(!row)return;
        if(Array.isArray(row.key)&&typeof row.key[0]==='string'){
          const key=rewriteKey(row.key[0],aliases);
          if(key!==row.key[0]){const next=[key,...row.key.slice(1)],value=row.value;
            const check=store.get(next);check.onsuccess=()=>{if(check.result===undefined)store.put(value,next)};
          }
        }
        row.continue();
      };
      tx.oncomplete=()=>{db.close();resolve()};tx.onabort=()=>{db.close();reject(tx.error)};
    };
  })}catch{/* The original drafts survive any storage quota or access error. */}
}
export async function migrateCatalogIdentity(sourceId,books){
  return migrateIdentities(new Map(books.filter(b=>b.book_id&&b.id).map(b=>['p'+sourceId+'-'+b.book_id,b.id])));
}
async function saveFromSource(local,source,book,id,summary,destination){
  const m=json(await sourceRead(source,book.locator.manifest,MiB,book.locator.sha256)),files=filesFor(m,book);
  const bytes=new Map();
  for(const [path,file] of files){
    const data=await sourceRead(source,book.path+'/'+path,file.bytes,file.sha256);
    valid(data.length===file.bytes,'书稿文件不完整');
    bytes.set(path,data);
  }
  return local.saveBook({id,summary:{...summary,start:m.chapters[0],edition:m.edition,editions:[],
    sourceCatalog:source.url,library_source:source.name,source_revision:book.locator.sha256},files:bytes,destination,chapters:m.chapters});
}

export async function saveCatalogBookToFolder(local,source,book){
  const destination=local.captureDestination();
  valid(destination.handle,'请先选择书库');
  const state=await local.directoryStatus();
  valid(state.permission==='granted','请重新授权书库文件夹');
  valid(validSource(source)&&source.id===await sha(enc.encode(source.url)),'无效书库来源');
  const official=await defaultSource();
  valid(source.id!==official.id||source.url===official.url,'无效公版书库身份');
  const transport=source.id===official.id?{...official,transport_url:'/api/public-library/catalog.json'}:source;
  const entry=(await catalog(transport,{liveOnly:true,deadline:Date.now()+24000})).find(row=>row.id===book.book_id&&row.locator.sha256===book.revision);
  valid(entry,'目录有变化，请先刷新');
  const id='r'+await sha(enc.encode(source.id+':'+entry.id));
  valid(id===book.id,'书籍标识与来源不匹配');
  return saveFromSource(local,transport,entry,id,book,destination);
}
export async function openPublicShelf(local,{onlyLocal=false,liveOnly=false,chosen=new URLSearchParams(location.search).get('source'),onSourceChange,probeDeadline,deferPicker=false,useRegistry=false}={}){
  const builtins=deferPicker&&!useRegistry?await officialSources():[];
  const sources=onlyLocal?[]:builtins.some(s=>s.id===chosen)?builtins:await sourceRegistry(local,probeDeadline);
  // Probing a saved source in the background cannot touch the live source UI.
  const select=deferPicker?document.createElement('select'):document.querySelector('#publicSourcePicker');
  if(!onlyLocal)select.replaceChildren();let source;
  const groups=new Map(), fallback=await defaultSource();
  const labels={official:'官方',community:'社区',custom:'非官方'};
  for(const s of sources){
    try{
      valid(validSource(s));
      const category=typeof s.category==='string'?s.category.slice(0,40):'';
      const groupName=labels[s.kind]+(category?' · '+category:'');
      let group=groups.get(groupName);
      if(!group){group=document.createElement('optgroup');group.label=groupName;groups.set(groupName,group);select.append(group);}
      const o=document.createElement('option');o.value=s.id;o.textContent='订阅：'+s.name+(s.kind==='custom'?'（非官方）':'')+(s.stale?'（缓存）':'');
      const cacheLabel=s.stale?' · 登记缓存 '+(s.cacheAt===null?'时间未知':new Date(s.cacheAt).toLocaleDateString()):'';
      o.title=(typeof s.description==='string'?s.description.slice(0,160):'')+cacheLabel;
      group.append(o);
      if(s.id===chosen||(!chosen&&(!source||s.id===fallback.id)))source=s;
    }catch{/* Invalid entries do not hide the reader. */}
  }
  if(!onlyLocal){select.onchange=()=>{
    onSourceChange?.(select.value);
    const u=new URL(location.href);u.searchParams.set('source',select.value);u.hash='';location.assign(u);
  };}
  const details=new Map();let error=null,books=[];
  if(!source){
    error=Error('来源已撤回，请选择其他来源');
    if(!onlyLocal&&chosen){
      const unavailable=document.createElement('option');
      unavailable.value=chosen;unavailable.textContent='订阅来源不可用';unavailable.disabled=true;
      select.append(unavailable);select.value=chosen;
    }
  }
  else {
    select.value=source.id;
    // Automatic default fallback only considers verified active official sources.
    // Every independently registered source keeps its own book identity.
    const candidates=liveOnly&&!chosen?[source,...sources.filter(s=>s.id!==source.id&&s.autoFallback===true)]:[source];
    // Catalog probes share a finite budget after registry resolution. A slow
    // proxy, GitHub and an approved backup each get at most eight seconds.
    const deadline=liveOnly?(probeDeadline??Date.now()+24000):undefined;
    let verified=false;
    for(const candidate of candidates){
      if(liveOnly&&candidate.stale)continue;
      if(deadline!==undefined&&Date.now()>=deadline)break;
      try{books=await catalog(candidate,{liveOnly,deadline});source=candidate;error=null;verified=true;break;}
      catch(e){error=e;}
    }
    if(liveOnly&&!verified&&!error)error=Error('公共目录暂不可用');
    select.value=source.id;
    select.title=(typeof source.description==='string'?source.description.slice(0,160):'')+(source.stale?' · 登记缓存 '+(source.cacheAt===null?'时间未知':new Date(source.cacheAt).toLocaleDateString()):'');
  }
  const aliases=new Map();
  const identity=source?.url===officialMirrorUrl?fallback.id:source?.id;
  const summaries=await Promise.all(books.map(async(b,i)=>{
    const legacyId='p'+identity+'-'+b.id,id='r'+await sha(enc.encode(identity+':'+b.id)),langs=languageMap(b.edition_languages);
    aliases.set(legacyId,id);
    const s={id,legacyId,title:b.title,author:typeof b.author==='string'?b.author:'',color:i%4,local:false,public:true,cover:!!previewType(b.cover),start:'first',edition:safePart(b.edition)?b.edition:'V1',editions:Object.keys(langs),source_language:languageTag(b.source_language),translation_languages:languageList(b.translation_languages),edition_languages:langs,public_tags:Array.isArray(b.tags)?b.tags.filter(v=>typeof v==='string'):[],public_source:source.name};
    details.set(id,{b,s});return s;
  }));
  let activated=false;
  const activate=()=>{if(!activated){activated=true;return migrateIdentities(aliases)}return Promise.resolve()};
  if(!deferPicker)await activate();
  let active;
  return {error,source,sources,publicBooks:summaries,activate,async preview(id){
    const stored=onlyLocal&&local&&await local.loadBook(id).catch(()=>null);
    if(stored){
      const path=stored.summary.coverPath||stored.summary.cover_path||stored.m.files?.find(f=>previewType(f.path))?.path;
      const legacy=/^数据\/资源\/原文\/(?:图片|images)\/cover\.(png|jpe?g|webp)$/.exec(path);
      const type=previewType(path)||(legacy&&raster[legacy[1]]);
      valid(type);return new Blob([await local.readBytes(id,path)],{type});
    }
    const b=details.get(id)?.b,type=previewType(b?.cover);
    valid(type);
    return new Blob([await sourceRead(source,b.path+'/'+b.cover,512*1024)],{type});
  },async save(id){
    valid(local&&details.has(id),'无法保存此书');
    const destination=local.captureDestination();
    valid(destination.handle,'请先在私人书架选择本地书库文件夹');
    valid((await local.directoryStatus()).permission==='granted','请重新授权书库文件夹');
    const {b,s}=details.get(id);
    if(active?.id===id){active.book.then(v=>v.close()).catch(()=>{});active=null;}
    return saveFromSource(local,source,b,id,s,destination);
  },async request(path){
    if(path==='books')return {books:[...(local?await local.books():[]),...summaries],admin:false,direct_view:true,library_downloads:false};
    const u=new URL(path,'https://openbook.invalid/'),[,kind,key,section,c]=u.pathname.split('/'),id=aliases.get(key)||key;
    const stored=onlyLocal&&local&&await local.loadBook(id).catch(()=>null);
    valid(kind==='book'&&(stored||details.has(id))&&(!section||section==='chapter'),'只读模式不支持此操作');
    let slot=active;
    if(!slot||slot.id!==id||slot.revision!==stored?.revision){
      active?.book?.then(v=>v.close()).catch(()=>{});
      slot=active={id,revision:stored?.revision};
      slot.book=(stored?openBook(source,stored.b,stored.summary,{m:stored.m,readFile:stored.readFile,bytes:p=>local.readBytes(id,p)}):openBook(source,details.get(id).b,details.get(id).s)).catch(e=>{if(active===slot)active=null;throw e});
    }
    const book=await slot.book,ed=u.searchParams.get('edition');const edition=book.info.editions.includes(ed)?ed:book.info.edition;
    if(section==='chapter')return book.chapter(decodeURIComponent(c),edition);
    return {...book.info,edition,sourceCatalog:stored?stored.summary.sourceCatalog:source.url};
  }};
}
