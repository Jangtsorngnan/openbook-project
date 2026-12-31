// Device-local private library; no network operations or server-side writes.
// Selected directories own their files; IndexedDB also opens older offline copies.
const MiB=1024*1024, maxTotal=160*MiB, maxFile=32*MiB, maxFiles=2500;
const enc=new TextEncoder(), utf8=new TextDecoder('utf-8',{fatal:true});
const fail=(ok,msg='书稿格式无效')=>{if(!ok)throw Error(msg)};
const unavailableDirectory=handle=>new Error('找不到已选书库「'+handle.name+'」中的目录项。请选择实际书库目录，避免使用目录链接。');
const plain=x=>x!==null&&typeof x==='object'&&!Array.isArray(x);
const part=p=>typeof p==='string'&&p.length>0&&enc.encode(p).length<=180&&!p.startsWith('.')&&!/[. ]$/.test(p)&&!/[\u0000-\u001f\u007f<>:"\\|?*%#/]/.test(p);
const pathOK=p=>typeof p==='string'&&enc.encode(p).length<=600&&p.split('/').length<=12&&p.split('/').every(part);
const languageFolder=s=>s.length<=35&&/^[a-z]{2,3}(?:-[a-z0-9]{2,8})*$/.test(s);
const chapter=/^[\p{L}\p{N}_-]+$/u;
const reserved=new Set(['译文','原文','资源','参考','术语','__proto__','constructor','prototype']);
import {sha256 as sha} from './sha256.js?v=1';
const json=b=>JSON.parse(utf8.decode(b));
const request=r=>new Promise((resolve,reject)=>{r.onsuccess=()=>resolve(r.result);r.onerror=()=>reject(r.error)});
const done=tx=>new Promise((resolve,reject)=>{tx.oncomplete=resolve;tx.onabort=tx.onerror=()=>reject(tx.error||Error('本地存储失败'))});
const safeId=id=>typeof id==='string'&&/^[a-zA-Z0-9_.-]{1,240}$/.test(id)&&!['.','..'].includes(id);
const signature=files=>Array.isArray(files)?JSON.stringify(files
  .filter(f=>plain(f)&&typeof f.path==='string')
  .map(f=>[f.path,f.bytes,f.sha256]).sort((a,b)=>a[0].localeCompare(b[0]))):null;
function normalizedFiles(input){
  fail(input instanceof Map&&input.size<=maxFiles&&input.size>0);
  const seen=new Set(), files=new Map();let total=0;
  for(const [path,value] of input){
    fail(pathOK(path)&&path.startsWith('数据/')&&!seen.has(path.toLowerCase()));
    fail(value instanceof Uint8Array||value instanceof ArrayBuffer);
    const bytes=new Uint8Array(value);total+=bytes.length;
    fail(bytes.length<=maxFile&&total<=maxTotal,'书稿超过本地导入大小上限');
    seen.add(path.toLowerCase());files.set(path,bytes);
  }
  return {files,total};
}
// An explicit manifest may define a valid non-filename chapter order. It must
// describe exactly the originals we actually have, without omissions or duplicates.
function validatedChapterOrder(declared,actual){
  if(!Array.isArray(declared)||declared.length!==actual.length)return null;
  const expected=new Set(actual),seen=new Set();
  for(const id of declared){if(typeof id!=='string'||!expected.has(id)||seen.has(id))return null;seen.add(id);}
  return declared.slice();
}
const coverLocations=[
  ['数据/资源',['svg','jpg','png','webp','jpeg'].map(ext=>'封面.'+ext)],
  ...['图片','images'].map(sub=>['数据/资源/原文/'+sub,['jpg','jpeg','png','webp'].map(ext=>'cover.'+ext)])
];
async function prepare(id,summary,input,declaredChapters){
  fail(safeId(id));const {files,total}=normalizedFiles(input);
  let chapters=[];const explicitOrders=new Map(),editionPaths=new Map(),folders=new Map();let project={};
  if(files.has('数据/项目.json')){project=json(files.get('数据/项目.json'));fail(plain(project));}
  for(const [path,data] of files){
    const nested=/^数据\/译文\/([^/]+)\/([^/]+)\/([^/]+)\.json$/.exec(path);
    if(nested)fail(languageFolder(nested[1])&&!reserved.has(nested[2]));
    const m=nested?nested.slice(1):/^数据\/(原文)\/([^/]+)\.json$/.exec(path);
    if(!m||!chapter.test(m[2]))continue;
    if(m[1]==='原文'){
      const raw=json(data),blocks=Array.isArray(raw)?raw:raw?.blocks,ids=new Set();
      fail(Array.isArray(blocks)&&blocks.length>0);
      for(const block of blocks){fail(plain(block)&&typeof block.id==='string'&&/^[\p{L}\p{N}_:.\-]{1,200}$/u.test(block.id)&&!ids.has(block.id)&&['heading','paragraph','quote','list','table','caption','note','gap','figure'].includes(block.kind)&&(!Object.hasOwn(block,'text')||typeof block.text==='string'||(block.kind==='note'&&block.text===null)));ids.add(block.id)}
      chapters.push(m[2]);
      if(plain(raw)&&Number.isSafeInteger(raw.order))explicitOrders.set(m[2],raw.order);
    }else if(!reserved.has(m[1])){
      const raw=json(data);fail(plain(raw)&&Object.values(raw).every(x=>typeof x==='string'));
      const lang=nested[1];
      fail(!folders.has(m[1])||folders.get(m[1])===lang,'译本 ID 重复');
      folders.set(m[1],lang);
      editionPaths.set(m[1],(editionPaths.get(m[1])||0)+Number(Object.values(raw).some(x=>x.trim())));
    }
  }
  fail(chapters.length>0,'没有找到可读的原文章节');
  const declared=declaredChapters===undefined?null:validatedChapterOrder(declaredChapters,chapters);
  if(declaredChapters!==undefined)fail(declared,'书包章节清单与实际原文不符');
  if(explicitOrders.size===chapters.length&&new Set(explicitOrders.values()).size===chapters.length){
    chapters.sort((a,b)=>explicitOrders.get(a)-explicitOrders.get(b));
  }else if(declared)chapters=declared;
  else chapters.sort((a,b)=>a.localeCompare(b,undefined,{numeric:true}));
  const editions=[...editionPaths.keys()].sort((a,b)=>a.localeCompare(b,undefined,{numeric:true}));
  const edition=(editions.includes(project.edition)?project.edition:editions.includes(summary?.edition)?summary.edition:editions[0])||'V1';
  if(!editions.length)editions.push(edition);
  const coverPath=coverLocations.flatMap(([dir,names])=>names.map(name=>dir+'/'+name)).find(path=>files.has(path));
  const languageMap=plain(project.edition_languages)?Object.fromEntries(Object.entries(project.edition_languages).filter(([k,v])=>editions.includes(k)&&typeof v==='string'&&v.length<=64)):{};
  for(const [id,lang] of folders)if(lang)languageMap[id]=lang;
  const translation_languages=[...new Set([...editionPaths].filter(([,n])=>n).map(([e])=>languageMap[e]||project.target_language).filter(v=>typeof v==='string'&&v.length<=64))];
  const manifest={schema:1,id,edition,chapters,bytes:total,files:await Promise.all([...files].map(async([path,data])=>({path,bytes:data.byteLength,sha256:await sha(data)})))};
  const title=String(project.title||summary?.title||'未命名书籍').slice(0,480),author=String(project.author||summary?.author||'').slice(0,480);
  const record={id,summary:{...summary,id,title,author,source_only:![...editionPaths.values()].some(Boolean),processing_status:project.processing_status,start:chapters.includes(project.start)?project.start:chapters[0],edition,editions,source_language:project.source_language||summary?.source_language||null,translation_languages,edition_languages:languageMap,description:project.description||summary?.description||'',local:true,cover:!!coverPath,coverPath},manifest};
  return {record,files};
}
// Standard portable ZIP: no encryption, ZIP64, spanning, symlink, unsafe paths,
// duplicate files or uncontrolled expansion. Central-directory sizes are bounded.
function crc32(bytes){let c=0xffffffff;for(const b of bytes){c^=b;for(let i=0;i<8;i++)c=(c>>>1)^((c&1)?0xedb88320:0);}return (c^0xffffffff)>>>0;}
// Small, uncompressed UTF-8 ZIP for the same validated files the reader imports.
export async function portableBook({id,summary,files}){
  const prepared=await prepare(id,summary,files);
  const chunks=[],directory=[];
  let offset=0,dirSize=0;
  const header=(size,fields)=>{
    const bytes=new Uint8Array(size),v=new DataView(bytes.buffer);
    for(const [at,value,wide] of fields)v[wide?'setUint32':'setUint16'](at,value,true);
    return bytes;
  };
  for(const [path,data] of [...prepared.files,['manifest.json',enc.encode(JSON.stringify(prepared.record.manifest))]]){
    const name=enc.encode(path),crc=crc32(data),n=data.length;
    const file=header(30,[[0,0x04034b50,1],[4,20],[6,2048],[12,33],[14,crc,1],[18,n,1],[22,n,1],[26,name.length]]);
    const entry=header(46,[[0,0x02014b50,1],[4,20],[6,20],[8,2048],[14,33],[16,crc,1],[20,n,1],[24,n,1],[28,name.length],[42,offset,1]]);
    chunks.push(file,name,data);directory.push(entry,name);
    offset+=30+name.length+n;dirSize+=46+name.length;
  }
  const count=directory.length/2;
  fail(offset+dirSize+22<=maxFile,'书包超过导入大小上限');
  return new Blob([...chunks,...directory,header(22,[[0,0x06054b50,1],[8,count],[10,count],[12,dirSize,1],[16,offset,1]])],{type:'application/zip'});
}
async function inflateBounded(data,n){
  const stream=new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate-raw')).getReader();
  const out=new Uint8Array(n);let pos=0;
  try{while(true){const {value,done}=await stream.read();if(done)break;fail(pos+value.length<=n,'ZIP 解压长度不符');out.set(value,pos);pos+=value.length;}fail(pos===n);return out;}
  finally{await stream.cancel().catch(()=>{});}
}
export async function unzip(file){
  fail(file.size<=maxFile,'ZIP 文件超过大小上限');const bytes=new Uint8Array(await file.arrayBuffer()),v=new DataView(bytes.buffer);
  const u16=i=>v.getUint16(i,true),u32=i=>v.getUint32(i,true);
  let e=bytes.length-22;for(;e>=Math.max(0,bytes.length-65557);e--)if(u32(e)===0x06054b50&&e+22+u16(e+20)===bytes.length)break;
  fail(e>=0&&e>=bytes.length-65557&&u32(e)===0x06054b50&&u16(e+4)===0&&u16(e+6)===0&&u16(e+8)===u16(e+10));
  const count=u16(e+10),end=u32(e+12)+u32(e+16);let ptr=u32(e+16),total=0;const files=new Map(),seen=new Set();
  fail(count<=maxFiles+40&&end===e&&ptr<=end);
  for(let i=0;i<count;i++){
    fail(ptr+46<=end&&u32(ptr)===0x02014b50);const flags=u16(ptr+8),method=u16(ptr+10),crc=u32(ptr+16),compressed=u32(ptr+20),n=u32(ptr+24),nl=u16(ptr+28),extra=u16(ptr+30),comment=u16(ptr+32),at=u32(ptr+42),mode=u32(ptr+38)>>>16;
    fail(ptr+46+nl+extra+comment<=end&&!(flags&1)&&[0,8].includes(method)&&(mode&0xf000)!==0xa000);
    const name=utf8.decode(bytes.subarray(ptr+46,ptr+46+nl));ptr+=46+nl+extra+comment;
    const dir=name.endsWith('/'),path=dir?name.slice(0,-1):name;fail(pathOK(path)&&!seen.has(path.toLowerCase()));seen.add(path.toLowerCase());
    if(dir)continue;total+=n;fail(n<=maxFile&&total<=maxTotal&&files.size<maxFiles+1);
    fail(at+30<=u32(e+16)&&u32(at)===0x04034b50&&u16(at+6)===flags&&u16(at+8)===method);
    const localName=u16(at+26),dataAt=at+30+localName+u16(at+28);fail(dataAt+compressed<=u32(e+16)&&utf8.decode(bytes.subarray(at+30,at+30+localName))===name);
    const data=bytes.subarray(dataAt,dataAt+compressed),out=method===0?new Uint8Array(data):await inflateBounded(data,n);
    fail(out.length===n&&crc32(out)===crc,'ZIP CRC 校验失败');files.set(path,out);
  }
  fail(ptr===end);return files;
}
async function importedGroups(files){
  const groups=new Map();let expanded=0,count=0;
  function add(path,data){
    expanded+=data.length;count++;fail(expanded<=maxTotal&&count<=maxFiles+1,'导入解包数据超过大小上限');
    fail(pathOK(path),'文件路径无效');const parts=path.split('/'),idx=parts.indexOf('数据');
    if(idx<0){if(parts.at(-1)==='manifest.json'){const key=parts.slice(0,-1).join('/');const g=groups.get(key)||{files:new Map()};fail(!g.manifest);g.manifest=data;groups.set(key,g);}return;}
    const key=parts.slice(0,idx).join('/'),g=groups.get(key)||{files:new Map()};const rel=parts.slice(idx).join('/');
    fail(!g.files.has(rel)&&g.files.size<maxFiles);g.files.set(rel,data);groups.set(key,g);
  }
  let total=0;
  for(const f of files){
    const path=f.webkitRelativePath||f.name, packed=!f.webkitRelativePath&&/\.zip$/i.test(f.name);
    const parts=path.split('/');
    if(parts.some(p=>p.startsWith('.')))continue;
    if(!packed&&!parts.includes('数据')&&parts.at(-1)!=='manifest.json')continue;
    fail(pathOK(path)&&f.size<=maxFile);total+=f.size;fail(total<=maxTotal,'导入文件过大');
    if(packed){for(const [p,b] of await unzip(f))add(p,b);}
    else {
      let bytes;
      try{bytes=await f.arrayBuffer();}
      catch(error){if(error.name==='NotFoundError')throw Error('找不到导入文件「'+f.name+'」，请重新选择书稿');throw error;}
      add(path,new Uint8Array(bytes));
    }
  }
  return groups;
}
async function checkImportedManifest(raw,files){
  if(!raw)return;fail(raw.length<=MiB);const m=json(raw);fail(m?.schema===1&&Array.isArray(m.files)&&m.files.length===files.size);
  let total=0;const seen=new Set();for(const f of m.files){const b=files.get(f.path);fail(b&&!seen.has(f.path)&&b.length===f.bytes&&await sha(b)===f.sha256,'书包清单校验失败');seen.add(f.path);total+=b.length;}fail(total===m.bytes);return m;
}
function canonicalSubscription(input){
  fail(typeof input==='string'&&input.length<=1024&&!input.includes('\\'),'书库地址无效');
  let u=new URL(input.trim());
  fail(u.protocol==='https:'&&!u.username&&!u.password&&!u.search&&!u.hash,'订阅地址须为公开 HTTPS 目录');
  const simple=x=>/^[a-zA-Z0-9_.-]{1,120}$/.test(x)&&!['.','..'].includes(x);
  if(['github.com','gitee.com'].includes(u.hostname)){
    const parts=u.pathname.split('/').filter(Boolean);
    if(parts.length===2&&parts.every(simple)){
      const [owner,rawRepo]=parts,repo=rawRepo.replace(/\.git$/,'');fail(simple(repo));
      u=new URL(u.hostname==='github.com'
        ?'https://raw.githubusercontent.com/'+owner.toLowerCase()+'/'+repo.toLowerCase()+'/main/catalog.json'
        :'https://gitee.com/'+owner+'/'+repo+'/raw/main/catalog.json');
    }
  }
  fail(u.pathname.endsWith('/catalog.json'),'请输入 Git 仓库地址或以 catalog.json 结尾的目录');
  if(u.hostname==='raw.githubusercontent.com'){
    const parts=u.pathname.split('/');if(parts.length>=5){parts[1]=parts[1].toLowerCase();parts[2]=parts[2].toLowerCase();u.pathname=parts.join('/');}
  }
  return u.href;
}
export async function openBrowserLibrary({database='openbook-private-library',indexedDB:factory=globalThis.indexedDB}={}){
  fail(factory,'当前浏览器不支持本地书库存储');const opening=factory.open(database,2);
  opening.onupgradeneeded=()=>{const db=opening.result;if(!db.objectStoreNames.contains('books'))db.createObjectStore('books',{keyPath:'id'});if(!db.objectStoreNames.contains('files'))db.createObjectStore('files');if(!db.objectStoreNames.contains('subscriptions'))db.createObjectStore('subscriptions',{keyPath:'id'});if(!db.objectStoreNames.contains('settings'))db.createObjectStore('settings');};
  // An old tab may hold the database version open indefinitely. Close any
  // connection which completes after a blocked/timeout failure.
  const db=await new Promise((resolve,reject)=>{
    let settled=false;
    const finish=(fn,value)=>{if(settled)return;settled=true;clearTimeout(timer);fn(value)};
    const timer=setTimeout(()=>finish(reject,Error('本机书库存储连接超时')),3500);
    opening.onblocked=()=>finish(reject,Error('本机书库存储被其他页面占用'));
    opening.onerror=()=>finish(reject,opening.error||Error('本机书库存储连接失败'));
    opening.onsuccess=()=>{if(settled)opening.result.close();else finish(resolve,opening.result)};
  });db.onversionchange=()=>db.close();
  const range=id=>IDBKeyRange.bound([id],[id,[]]);
  function putFiles(store,id,files){store.delete(range(id));for(const [path,bytes] of files)store.put(bytes,[id,path]);}
  const get=(store,key)=>request(db.transaction(store).objectStore(store).get(key));
  const list=store=>request(db.transaction(store).objectStore(store).getAll());
  // The browser receives only an explicit user-selected handle. Never enumerate
  // the OS or request permission during startup or on an automatic refresh.
  let directory=await get('settings','directory').catch(()=>null),directoryEpoch=0;
  let indexedDirectory=null, pendingIndex=null, indexedReadable=false;
  const captureDestination=()=>({handle:directory,epoch:directoryEpoch});
  async function permission(handle,mode='readwrite'){try{return await handle.queryPermission({mode});}catch{return 'denied';}}
  async function directoryStatus(){
    return {configured:!!directory,name:directory?.name||'',permission:directory?await permission(directory):'prompt',
      readable:!!directory&&await permission(directory,'read')==='granted',indexedReadable};
  }
  async function rememberDirectory(handle){
    const saved=await get('settings','directoryKeys')||[];
    let key;
    for(const row of saved){
      if(await handle.isSameEntry(row.handle)){key=row.key;break;}
    }
    key??=crypto.randomUUID();
    const tx=db.transaction('settings','readwrite'),completion=done(tx),settings=tx.objectStore('settings');
    settings.put([{handle,key},...saved.filter(row=>row.key!==key)].slice(0,24),'directoryKeys');
    settings.put(handle,'directory');settings.put(key,'directoryKey');await completion;
    return key;
  }
  function invalidateDirectory(){
    directoryEpoch++;
    indexedDirectory=null;pendingIndex=null;indexedReadable=false;
  }
  async function setDirectory(handle){
    fail(handle?.kind==='directory'&&typeof handle.getDirectoryHandle==='function','请选择本机书库文件夹');
    fail(await permission(handle)==='granted','尚未授权访问此文件夹');
    // A saved grant can outlive a moved directory or an unavailable link.
    try{for await(const entry of handle.entries())break;}
    catch(error){if(error.name==='NotFoundError')throw unavailableDirectory(handle);throw error;}
    await rememberDirectory(handle);
    directory=handle;invalidateDirectory();
    return directoryStatus();
  }
  async function forgetDirectory(){
    const tx=db.transaction('settings','readwrite'),completion=done(tx);
    const settings=tx.objectStore('settings');settings.delete('directory');settings.delete('directoryKey');await completion;
    directory=null;invalidateDirectory();
  }
  async function requestDirectoryAccess(){
    // Called directly by a click handler; requestPermission needs activation.
    fail(directory,'尚未选择本机文件夹');const state=await directory.requestPermission({mode:'readwrite'});
    fail(state==='granted','未获得文件夹权限，请重新选择');return directoryStatus();
  }
  async function getChild(handle,name){
    try{return await handle.getDirectoryHandle(name);}catch(e){if(e.name==='NotFoundError'||e.name==='TypeMismatchError')return null;throw e;}
  }
  async function getFile(handle,name){
    try{return await handle.getFileHandle(name);}catch(e){if(e.name==='NotFoundError'||e.name==='TypeMismatchError')return null;throw e;}
  }
  async function fileJSON(dir,name,limit=MiB){
    const handle=await getFile(dir,name);if(!handle)return null;
    const file=await handle.getFile();fail(file.size<=limit,'目录资料超过大小上限');
    return json(await file.arrayBuffer());
  }
  async function chapterNames(dir){
    const names=[];
    for await(const [name,handle] of dir.entries()){
      if(handle.kind==='file'&&name.endsWith('.json')&&chapter.test(name.slice(0,-5))&&part(name)){
        names.push(name.slice(0,-5));fail(names.length<=maxFiles,'章节文件过多');
      }
    }
    return names.sort((a,b)=>a.localeCompare(b,undefined,{numeric:true}));
  }
  async function indexBook(root,data,key,relativeName,libraryName){
    const original=await getChild(data,'原文');if(!original)return null;
    let chapters=await chapterNames(original);if(!chapters.length)return null;
    const project=await fileJSON(data,'项目.json')||{};
    fail(plain(project));
    const managed=/^openbook-[A-Za-z0-9_.-]{1,48}-[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(root.name)||/ \[ob-[a-f0-9]{8}\]$/.test(root.name);
    const stored=await fileJSON(root,'manifest.json');
    if(managed&&!stored)return null;
    // A linked library is indexed by filenames, not by reading every chapter.
    // Reuse a complete existing manifest order when it still names those files.
    const declared=stored?.schema===1?validatedChapterOrder(stored.chapters,chapters):null;
    if(declared)chapters=declared;
    const id=safeId(stored?.id)?stored.id:'folder-'+await sha(enc.encode(JSON.stringify([key,relativeName])));
    const editions=[],knownChapters=new Set(chapters);
    const folders=new Map();
    async function scanEditions(dir,lang){
      for await(const [name,handle] of dir.entries()){
      if(handle.kind==='directory'&&part(name)&&!reserved.has(name)&&
         !['源文件','进度','术语库','交付','清洗','_工作','备份'].includes(name)&&
         (await chapterNames(handle)).some(c=>knownChapters.has(c))){
          fail(!folders.has(name),'译本 ID 重复');
          folders.set(name,lang);editions.push(name);
        }
      }
    }
    const translations=await getChild(data,'译文');
    if(translations)for await(const [lang,dir] of translations.entries()){
      if(dir.kind==='directory'&&languageFolder(lang))await scanEditions(dir,lang);
    }
    editions.sort((a,b)=>b.localeCompare(a,undefined,{numeric:true}));
    const edition=[project.edition,stored?.edition,...editions].find(e=>editions.includes(e))||'V1';
    const translated=editions.slice();
    if(!editions.length)editions.push(edition);
    let coverPath;
    for(const [dir,names] of coverLocations){
      let folder=data;
      for(const part of dir.split('/').slice(1)){
        folder=await getChild(folder,part);
        if(!folder)break;
      }
      if(!folder)continue;
      for(const name of names){
        if(await getFile(folder,name)){coverPath=dir+'/'+name;break;}
      }
      if(coverPath)break;
    }
    const languages=plain(project.edition_languages)?project.edition_languages:{};
    const edition_languages=Object.fromEntries(editions.filter(e=>typeof languages[e]==='string').map(e=>[e,languages[e]]));
    for(const [id,lang] of folders)if(lang)edition_languages[id]=lang;
    const translation_languages=[...new Set(translated.map(e=>edition_languages[e]||project.target_language).filter(v=>typeof v==='string'&&v.length<=64))];
    const summary={id,title:String(project.title||root.name).slice(0,480),author:String(project.author||'').slice(0,480),
      start:chapters.includes(project.start)?project.start:chapters[0],edition,editions,source_language:project.source_language||null,
      translation_languages,edition_languages,description:project.description||'',public_tags:Array.isArray(project.public_tags)?project.public_tags:[],
      source_only:!translated.length,processing_status:project.processing_status,library_path:[libraryName,relativeName].filter(Boolean).join('/'),
      local:true,storage:'folder',cover:!!coverPath,coverPath};
    if(typeof stored?.library_source==='string')summary.library_source=stored.library_source;
    if(typeof stored?.source_revision==='string')summary.source_revision=stored.source_revision;
    return {id,summary,manifest:{schema:1,id,edition,chapters,editionFolders:Object.fromEntries(folders)},root,signature:signature(stored?.files),order:Number(stored?.saved_at)||0};
  }
  async function scanDirectory(selected,key){
    const records=new Map(),skipped=[];let visited=0;
    async function index(root,relativeName){
      try{
        const data=await getChild(root,'数据');if(!data)return;
        const record=await indexBook(root,data,key,relativeName,selected.name);
        if(!record)return;
        const previous=records.get(record.id);
        if(!previous||record.order>previous.order||(record.order===previous.order&&root.name>previous.root.name))records.set(record.id,record);
      }catch(error){skipped.push(String(root.name||'书稿')+': '+(error.name==='NotFoundError'?'文件已移动或不可读':error.message));}
    }
    await index(selected,'');
    try{
      for await(const [name,handle] of selected.entries()){
        fail(++visited<=1000,'文件夹项目太多；请选择更具体的书库目录');
        if(handle.kind==='directory'&&name!=='数据'&&part(name))await index(handle,name);
      }
    }catch(error){if(error.name==='NotFoundError')throw unavailableDirectory(selected);throw error;}
    return {records,skipped};
  }
  async function ensureDirectory(){
    const selected=directory,epoch=directoryEpoch;
    if(!selected||await permission(selected,'read')!=='granted'||epoch!==directoryEpoch)return null;
    if(indexedDirectory)return indexedDirectory;
    if(!pendingIndex){
      const current=(async()=>{
        const key=await get('settings','directoryKey')||await rememberDirectory(selected);
        const index=await scanDirectory(selected,key);
        if(epoch!==directoryEpoch)return null;
        return indexedDirectory=index;
      })();
      pendingIndex=current;
      current.finally(()=>{if(pendingIndex===current)pendingIndex=null;}).catch(()=>{});
    }
    return pendingIndex;
  }
  async function syncDirectory(){
    fail(directory&&await permission(directory,'read')==='granted','文件夹权限已失效；请重新授权');
    invalidateDirectory();
    const index=await ensureDirectory();fail(index,'书库已更换，请刷新');indexedReadable=true;
    return {ids:[...index.records.keys()],skipped:index.skipped};
  }
  function boundedDirectory(work){
    let timer;return Promise.race([work,new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('本机目录读取超时')),2500)})])
      .finally(()=>clearTimeout(timer));
  }
  async function directoryRecord(id){return (await boundedDirectory(ensureDirectory()).catch(()=>null))?.records.get(id);}
  async function readLinked(record,path){
    fail(pathOK(path)&&path.startsWith('数据/'));
    const names=path.split('/'),name=names.pop();
    let folder=record.root;
    try{
      for(const part of names){folder=await getChild(folder,part);if(!folder)return null;}
      const handle=await getFile(folder,name);if(!handle)return null;
      const file=await handle.getFile();fail(file.size<=maxFile,'书稿文件超过大小上限');
      return new Uint8Array(await file.arrayBuffer());
    }catch(error){if(error.name==='NotFoundError')return null;throw error;}
  }
  async function writeDirectory(result,destination){
    const selected=destination.handle;
    const checkDestination=async()=>{
      fail(destination.epoch===directoryEpoch&&selected===directory,'下载过程中更改了文件夹设置；未写入新目录');
      const saved=await get('settings','directory').catch(()=>null);
      fail(selected?!!saved&&await selected.isSameEntry(saved):!saved,'下载过程中更改了文件夹设置；未写入新目录');
    };
    await checkDestination();if(!selected)return;
    // A chosen destination is authoritative. Never silently switch destinations
    // if the browser revokes access; the existing IndexedDB copy is untouched.
    fail(await permission(selected)==='granted','文件夹写入权限已失效，请在私人书架重新授权，或取消关联后使用浏览器存储');
    // A random, fresh child avoids any collision with a user-owned book folder.
    // The manifest is published last; an incomplete directory is not imported.
    const {id,summary}=result.record,nonce=crypto.randomUUID();
    const label=Array.from(summary.title.replace(/[^\p{L}\p{M}\p{N} _·《》「」-]+/gu,' ').trim()).slice(0,40).join('').trim();
    const folderName=id.startsWith('text-')&&label?label+' [ob-'+nonce.slice(0,8)+']':'openbook-'+id.slice(0,48)+'-'+nonce;
    fail(!await getChild(selected,folderName)&&!await getFile(selected,folderName),'新目录名称意外冲突，请重试');
    await checkDestination();const root=await selected.getDirectoryHandle(folderName,{create:true});
    async function writeFile(path,bytes){
      const segments=path.split('/');let parent=root;
      for(const segment of segments.slice(0,-1))parent=await parent.getDirectoryHandle(segment,{create:true});
      const name=segments.at(-1);
      fail(!await getFile(parent,name)&&!await getChild(parent,name),'文件名冲突，未覆盖已有文件');
      const handle=await parent.getFileHandle(name,{create:true}),writer=await handle.createWritable();
      try{await writer.write(bytes);await writer.close();}catch(error){await writer.abort().catch(()=>{});throw error;}
    }
    for(const [path,bytes] of result.files){await checkDestination();await writeFile(path,bytes);}
    await checkDestination();await writeFile('manifest.json',enc.encode(JSON.stringify({...result.record.manifest,saved_at:Date.now(),library_source:result.record.summary.library_source||result.record.summary.public_source,source_revision:result.record.summary.source_revision},null,2)));
  }

  async function saveBook({id,summary={},files,destination=captureDestination(),chapters}){
    const result=await prepare(id,summary,files,chapters);
    if(destination.handle){
      await writeDirectory(result,destination);
      invalidateDirectory();
      return {...result.record.summary,storage:'folder'};
    }
    fail(!directory&&destination.epoch===directoryEpoch,'下载期间更换了书库，请重试');
    const tx=db.transaction(['books','files'],'readwrite'),completion=done(tx);
    tx.objectStore('books').put(result.record);putFiles(tx.objectStore('files'),id,result.files);await completion;
    return result.record.summary;
  }
  async function prepareImportGroup(name,g,manifest){
    const prior=manifest?.id;
    const contents=await Promise.all([...g.files].sort(([a],[b])=>a.localeCompare(b)).map(async([p,b])=>[p,await sha(b)]));
    const id=safeId(prior)?prior:'local-'+await sha(enc.encode(JSON.stringify(contents)));
    return prepare(id,{title:name.split('/').pop()},g.files,manifest?manifest.chapters??null:undefined);
  }
  async function importFiles(selected){
    const destination=captureDestination();
    fail(destination.handle&&await permission(destination.handle)==='granted','请先选择并授权书库文件夹');
    await ensureDirectory();
    const groups=await importedGroups(Array.from(selected));fail(groups.size>0,'请选择标准书目录或书籍 ZIP');
    const prepared=[];
    for(const [name,g] of groups){
      if(!g.files.size)continue;
      const manifest=await checkImportedManifest(g.manifest,g.files);
      prepared.push(await prepareImportGroup(name,g,manifest));
    }
    fail(prepared.length>0,'没有找到标准书稿目录');
    const writes=new Map();
    for(const result of prepared){
      const id=result.record.id,expected=signature(result.record.manifest.files);
      const existing=await directoryRecord(id);
      if(existing){fail(existing.signature===expected,'所选书库已有同一标识的另一份书稿，已保留原件');continue;}
      const pending=writes.get(id);
      if(pending)fail(signature(pending.record.manifest.files)===expected,'选择的书稿使用了重复标识');
      else writes.set(id,result);
    }
    try{for(const result of writes.values())await writeDirectory(result,destination);}
    catch(error){if(error.name==='NotFoundError')throw unavailableDirectory(destination.handle);throw error;}
    finally{invalidateDirectory();}
    return prepared.map(x=>x.record.id);
  }
  async function book(id){return await directoryRecord(id)||await get('books',id)||null;}
  async function books(){
    const cachedLoad=list('books'),epoch=directoryEpoch;
    cachedLoad.catch(()=>{});
    let index=null;
    try{index=await boundedDirectory((async()=>{
      // A still-granted handle may point to a removed drive. Recheck a
      // previously successful index before hiding older IndexedDB copies.
      if(indexedDirectory&&directory){
        const iter=directory.entries();
        try{await iter.next()}catch(error){if(epoch===directoryEpoch)indexedDirectory=null;throw error;}
        finally{Promise.resolve(iter.return?.()).catch(()=>{});}
      }
      return ensureDirectory();
    })())}catch{}
    if(epoch===directoryEpoch)indexedReadable=!!index;
    const records=epoch===directoryEpoch?index?.records||new Map():new Map();
    const cached=await cachedLoad;
    return [...records.values()].map(r=>r.summary).concat(cached.filter(r=>!records.has(r.id)).map(r=>r.summary));
  }
  return {books,book,
    loadBook:async id=>{
      const x=await book(id);fail(x,'本地书籍不存在');
      const {summary,manifest:m,root}=x,revision=directoryEpoch;
      const readFile=root?async path=>{
        fail(revision===directoryEpoch,'书库已更新，请重新打开此书');
        return readLinked(x,path);
      }:undefined;
      return {b:{id,path:id,bytes:m.bytes},m,summary,readFile,revision:root?revision:undefined};
    },
    importFiles,saveBook,captureDestination,directoryStatus,setDirectory,forgetDirectory,requestDirectoryAccess,syncDirectory,
    readBytes:async(id,path)=>{
      fail(pathOK(path));
      const linked=await directoryRecord(id);
      if(linked){const bytes=await readLinked(linked,path);fail(bytes,'书库文件不存在');return bytes;}
      const b=await get('files',[id,path]);fail(b,'本地书稿文件不存在');return new Uint8Array(b);
    },
    removeBook:async id=>{const tx=db.transaction(['books','files'],'readwrite'),completion=done(tx);tx.objectStore('books').delete(id);tx.objectStore('files').delete(range(id));await completion;},
    subscriptions:()=>list('subscriptions'),addSubscription:async(name,url)=>{const normalized=canonicalSubscription(url),id=await sha(enc.encode(normalized)),row={id,name:String(name||new URL(normalized).hostname).slice(0,160),url:normalized,kind:'custom'};const tx=db.transaction('subscriptions','readwrite'),completion=done(tx);tx.objectStore('subscriptions').put(row);await completion;return row;},
    removeSubscription:async id=>{const tx=db.transaction('subscriptions','readwrite'),completion=done(tx);tx.objectStore('subscriptions').delete(id);await completion;},close:()=>db.close()};
}
