// Read-only adapter for the existing shelf and reader. No site writes, credentials
// or server-side forwarding. A source is selected by its registered id, never by
// a URL from a link. One page lifetime owns one source and its validated data.
const MiB=1024*1024, digestPattern=/^[a-f0-9]{64}$/, chapterId=/^[\p{L}\p{N}_-]+$/u;
const valid=(condition,message='公开书库数据格式无效')=>{if(!condition)throw Error(message)};
const plain=v=>v!==null&&typeof v==='object'&&!Array.isArray(v);
const size=(v,max)=>Number.isSafeInteger(v)&&v>=0&&v<=max;
const enc=new TextEncoder(), utf8=new TextDecoder('utf-8',{fatal:true});
const sha=async bytes=>[...new Uint8Array(await crypto.subtle.digest('SHA-256',bytes))].map(v=>v.toString(16).padStart(2,'0')).join('');
const safePart=p=>typeof p==='string'&&p.length>0&&enc.encode(p).length<=180&&!p.startsWith('.')&&!/[. ]$/.test(p)&&!/[\u0000-\u001f\u007f<>:"\\|?*%#/]/.test(p);
const safePath=p=>typeof p==='string'&&enc.encode(p).length<=600&&p.split('/').length<=12&&p.split('/').every(safePart);
const here=(base,path)=>{valid(safePath(path));return new URL(path.split('/').map(encodeURIComponent).join('/'),base).href};
const json=b=>JSON.parse(utf8.decode(b));
async function read(url,limit,expected){
  const controller=new AbortController(), timer=setTimeout(()=>controller.abort(),30000);
  try{
    const response=await fetch(url,{credentials:'omit',redirect:'error',referrerPolicy:'no-referrer',cache:'no-store',signal:controller.signal});
    valid(response.ok,'书库暂时不可用，请换源或重试');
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
const reserved=new Set(['原文','参考','资源','术语','__proto__','constructor','prototype']);
async function openBook(source,b,summary,local){
  const m=local?.m||json(await sourceRead(source,b.locator.manifest,MiB,b.locator.sha256)),files=filesFor(m,b);
  const temp=new Map(),images=new Map(),chapters=new Map(),editions=new Set([m.edition]);
  for(const f of files.keys()){
    const parts=f.split('/');
    if(parts.length===3&&!reserved.has(parts[1])&&m.chapters.includes(parts[2].slice(0,-5))&&parts[2].endsWith('.json'))editions.add(parts[1]);
  }
  valid(!reserved.has(m.edition));
  async function bytes(path){
    const f=files.get(path);valid(f);
    const data=local?await local.bytes(path):await sourceRead(source,b.path+'/'+path,f.bytes,f.sha256);valid(data.length===f.bytes&&(!local||await sha(data)===f.sha256),'书稿文件不完整');return data;
  }
  async function get(path){
    if(!temp.has(path))temp.set(path,bytes(path).then(json).catch(e=>{temp.delete(path);throw e}));
    return temp.get(path);
  }
  const project=files.has('数据/项目.json')?await get('数据/项目.json'):{};
  valid(plain(project));const langs=languageMap(plain(project.edition_languages)?project.edition_languages:m.edition_languages);
  const language=e=>BookLanguages.code(Object.hasOwn(langs,e)?langs[e]:languageTag(project.target_language));
  const chain=e=>{
    const n=/^V(\d+)$/.exec(e);
    if(!n||files.has('数据/参考/版本继承/'+e+'.json'))return [e];
    return [e,...[...editions].filter(k=>/^V\d+$/.test(k)&&+k.slice(1)<+n[1]&&language(k)===language(e)).sort((a,b)=>+b.slice(1)-+a.slice(1))];
  };
  Object.assign(summary,{editions:[...editions],edition_languages:langs,start:m.chapters[0],edition:m.edition});
  const info={...summary,description:project.description,source_edition:project.source_edition,edition_metadata:project.edition_metadata,reference_editions:project.reference_editions,edition:m.edition,editions:[...editions],edition_languages:langs,start:m.chapters.includes(project.start)?project.start:m.chapters[0],toc:m.chapters.map((id,i)=>({id,title:'第 '+(i+1)+' 章'}))};
  async function chapter(code,edition){
    valid(m.chapters.includes(code)&&editions.has(edition));
    const original=await get('数据/原文/'+code+'.json'), blocks=Array.isArray(original)?original:original?.blocks;
    valid(Array.isArray(blocks)&&blocks.length>0);
    const translation=Object.create(null),ids=new Set();
    for(const v of chain(edition)){const path='数据/'+v+'/'+code+'.json';if(!files.has(path))continue;
      for(const [id,s] of Object.entries(mapOf(await get(path))))if(!translation[id]?.trim())translation[id]=s;}
    const out=[];
    for(const block of blocks){
      valid(plain(block)&&typeof block.id==='string'&&/^[\p{L}\p{N}_:.\-]{1,200}$/u.test(block.id)&&!ids.has(block.id));ids.add(block.id);
      valid(['heading','paragraph','quote','list','table','caption','note','gap','figure'].includes(block.kind));
      valid(block.text===undefined||typeof block.text==='string');valid(block.kind!=='heading'||block.level===undefined||(Number.isInteger(block.level)&&block.level>=1&&block.level<=6));
      const row={id:block.id,kind:block.kind,level:block.level,text:block.text||'',translated:translation[block.id]||''};
      if(block.kind==='figure'){
        const path=String(block.asset??block.file??'').replace(/^\.\//,'');
        const ext=path.split('.').pop().toLowerCase();
        if(path.startsWith('数据/资源/')&&files.has(path)&&Object.hasOwn(raster,ext)){
          if(!images.has(path)){
            const blob=new Blob([await bytes(path)],{type:raster[ext]});
            const bitmap=await createImageBitmap(blob).catch(()=>null);valid(bitmap,'书稿插图无法读取');
            bitmap.close();images.set(path,URL.createObjectURL(blob));
          }
          row.image=path;row.publicImageUrl=images.get(path);
        }
      }
      out.push(row);
    }
    valid(out.some(x=>x.kind!=='gap'&&(x.text.trim()||x.publicImageUrl)),'书稿章节没有可读正文或插图');
    const title=out.find(x=>x.kind==='heading');
    if(title)info.toc.find(x=>x.id===code).title=(title.translated||title.text).slice(0,110);
    return out;
  }
  return {info,chapter:(c,e)=>{const k=JSON.stringify([c,e]);if(!chapters.has(k))chapters.set(k,chapter(c,e).catch(x=>{chapters.delete(k);throw x}));return chapters.get(k)},close(){for(const u of images.values())URL.revokeObjectURL(u)}};
}
const officialUrl='https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/catalog.json';
async function defaultSource(){
  return {id:await sha(enc.encode(officialUrl)),name:'公版书库',url:officialUrl,kind:'official'};
}
async function sourceRead(source,path,limit,expected,validateBytes){
  const direct=path==='catalog.json'?source.url:here(source.url,path);
  if(source.kind==='official'&&source.url===officialUrl&&source.transport_url){
    const proxy=new URL(source.transport_url,location.origin);
    if(proxy.origin===location.origin&&proxy.pathname==='/api/public-library/catalog.json'){
      try{const bytes=await read(path==='catalog.json'?proxy.href:here(proxy.href,path),limit,expected);validateBytes?.(bytes);return bytes}
      catch{/* A failed optional transport must never change canonical source identity. */}
    }
  }
  const bytes=await read(direct,limit,expected);validateBytes?.(bytes);return bytes;
}
async function catalog(source){
  const key='obl.catalog.v1.'+source.id;
  try {
    const bytes=await sourceRead(source,'catalog.json',4*MiB,undefined,bytes=>entries(json(bytes))),data=json(bytes);
    const list=entries(data);
    try{localStorage.setItem(key,JSON.stringify(data))}catch{}
    return list;
  }catch(error){
    try{return entries(JSON.parse(localStorage.getItem(key)))}catch{throw error}
  }
}
function validSource(s){
  try{const u=new URL(s.url);return (s.status===undefined||s.status==='active')&&digestPattern.test(s.id)&&['community','official','custom'].includes(s.kind)&&u.protocol==='https:'&&!u.username&&!u.password&&!u.search&&!u.hash&&u.pathname.endsWith('/catalog.json')}
  catch{return false}
}
async function sourceRegistry(local){
  const fallback=await defaultSource();let results=[];
  try{
    results=json(await read('/api/public-sources',64*1024));valid(Array.isArray(results));
    const verified=await Promise.all(results.filter(validSource).map(async s=>s.id===await sha(enc.encode(s.url))?s:null));
    results=verified.filter(Boolean);
  }catch{results=[];}
  if(!results.some(s=>s.id===fallback.id))results.unshift(fallback);
  if(local)for(const s of await local.subscriptions())if(validSource(s)&&s.id===await sha(enc.encode(s.url))&&!results.some(x=>x.id===s.id))results.push(s);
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
export async function openPublicShelf(local,{onlyLocal=false}={}){
  const sources=onlyLocal?[]:await sourceRegistry(local);
  const params=new URLSearchParams(location.search), chosen=params.get('source'), select=document.querySelector('#publicSourcePicker');
  if(!onlyLocal)select.replaceChildren();let source,sourceCount=0;
  const groups=new Map(), fallback=await defaultSource();
  const labels={official:'官方',community:'社区',custom:'自定义'};
  for(const s of sources){
    try{
      valid(validSource(s));
      const category=typeof s.category==='string'?s.category.slice(0,40):'';
      const groupName=labels[s.kind]+(category?' · '+category:'');
      let group=groups.get(groupName);
      if(!group){group=document.createElement('optgroup');group.label=groupName;groups.set(groupName,group);select.append(group);}
      const o=document.createElement('option');o.value=s.id;o.textContent=s.name;
      if(typeof s.description==='string')o.title=s.description.slice(0,160);
      group.append(o);sourceCount++;
      if(s.id===chosen||(!chosen&&(!source||s.id===fallback.id)))source=s;
    }catch{/* Invalid entries do not hide the reader. */}
  }
  if(!onlyLocal){select.hidden=sourceCount<2;select.onchange=()=>{const u=new URL(location.href);u.searchParams.set('source',select.value);u.hash='';location.assign(u)};}
  const details=new Map();let error=null,books=[];
  if(!source)error=Error('来源已撤回，请选择其他来源');
  else {
    select.value=source.id;
    select.title=typeof source.description==='string'?source.description.slice(0,160):'';
    try{books=await catalog(source)}catch(e){error=e;}
  }
  const aliases=new Map();
  const summaries=await Promise.all(books.map(async(b,i)=>{
    const legacyId='p'+source.id+'-'+b.id,id='r'+await sha(enc.encode(source.id+':'+b.id)),langs=languageMap(b.edition_languages);
    aliases.set(legacyId,id);
    const s={id,legacyId,title:b.title,author:typeof b.author==='string'?b.author:'',color:i%4,local:false,public:true,cover:!!previewType(b.cover),start:'first',edition:safePart(b.edition)?b.edition:'V1',editions:Object.keys(langs),source_language:languageTag(b.source_language),translation_languages:languageList(b.translation_languages),edition_languages:langs,public_tags:Array.isArray(b.tags)?b.tags.filter(v=>typeof v==='string'):[],public_source:source.name};
    details.set(id,{b,s});return s;
  }));
  await migrateIdentities(aliases);
  let active;
  return {error,source,async preview(id){
    const stored=local&&await local.loadBook(id).catch(()=>null);
    if(stored){
      const path=stored.summary.coverPath||stored.summary.cover_path||stored.m.files.find(f=>previewType(f.path))?.path,type=previewType(path);
      valid(type);return new Blob([await local.readBytes(id,path)],{type});
    }
    const b=details.get(id)?.b,type=previewType(b?.cover);
    valid(type);
    return new Blob([await sourceRead(source,b.path+'/'+b.cover,512*1024)],{type});
  },async save(id){
    valid(local&&details.has(id),'无法保存此书');
    const destination=local.captureDestination();
    const {b,s}=details.get(id);
    const m=json(await sourceRead(source,b.locator.manifest,MiB,b.locator.sha256)),files=filesFor(m,b);
    const bytes=new Map();
    for(const [path,f] of files){
      const data=await sourceRead(source,b.path+'/'+path,f.bytes,f.sha256);
      valid(data.length===f.bytes,'书稿文件不完整');bytes.set(path,data);
    }
    if(active?.id===id){active.book.then(v=>v.close()).catch(()=>{});active=null;}
    return local.saveBook({id,summary:{...s,start:m.chapters[0],edition:m.edition,editions:[]},files:bytes,destination});
  },async request(path){
    if(path==='books')return {books:[...(local?await local.books():[]),...summaries],admin:false,direct_view:true,library_downloads:false};
    const u=new URL(path,'https://openbook.invalid/'),[,kind,key,section,c]=u.pathname.split('/'),id=aliases.get(key)||key;
    const stored=local&&await local.loadBook(id).catch(()=>null);
    valid(kind==='book'&&(stored||details.has(id))&&(!section||section==='chapter'),'只读模式不支持此操作');
    let slot=active;
    if(!slot||slot.id!==id){
      active?.book?.then(v=>v.close()).catch(()=>{});
      slot=active={id};
      slot.book=(stored?openBook(source,stored.b,stored.summary,{m:stored.m,bytes:p=>local.readBytes(id,p)}):openBook(source,details.get(id).b,details.get(id).s)).catch(e=>{if(active===slot)active=null;throw e});
    }
    const book=await slot.book,ed=u.searchParams.get('edition');const edition=book.info.editions.includes(ed)?ed:book.info.edition;
    if(section==='chapter')return book.chapter(decodeURIComponent(c),edition);
    return {...book.info,edition};
  }};
}
