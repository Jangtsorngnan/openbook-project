// Device-local private library; no network operations or server-side writes.
// Use one atomic IndexedDB transaction for metadata and file bytes.
const MiB=1024*1024, maxTotal=160*MiB, maxFile=32*MiB, maxFiles=2500;
const enc=new TextEncoder(), utf8=new TextDecoder('utf-8',{fatal:true});
const fail=(ok,msg='书稿格式无效')=>{if(!ok)throw Error(msg)};
const plain=x=>x!==null&&typeof x==='object'&&!Array.isArray(x);
const part=p=>typeof p==='string'&&p.length>0&&enc.encode(p).length<=180&&!p.startsWith('.')&&!/[. ]$/.test(p)&&!/[\u0000-\u001f\u007f<>:"\\|?*%#/]/.test(p);
const pathOK=p=>typeof p==='string'&&enc.encode(p).length<=600&&p.split('/').length<=12&&p.split('/').every(part);
const chapter=/^[\p{L}\p{N}_-]+$/u;
const reserved=new Set(['原文','资源','参考','术语','__proto__','constructor','prototype']);
const sha=async b=>[...new Uint8Array(await crypto.subtle.digest('SHA-256',b))].map(v=>v.toString(16).padStart(2,'0')).join('');
const json=b=>JSON.parse(utf8.decode(b));
const request=r=>new Promise((resolve,reject)=>{r.onsuccess=()=>resolve(r.result);r.onerror=()=>reject(r.error)});
const done=tx=>new Promise((resolve,reject)=>{tx.oncomplete=resolve;tx.onabort=tx.onerror=()=>reject(tx.error||Error('本地存储失败'))});
const safeId=id=>typeof id==='string'&&/^[a-zA-Z0-9_.-]{1,240}$/.test(id)&&!['.','..'].includes(id);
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
async function prepare(id,summary,input){
  fail(safeId(id));const {files,total}=normalizedFiles(input);
  const chapters=[],editionPaths=new Map();let project={};
  if(files.has('数据/项目.json')){project=json(files.get('数据/项目.json'));fail(plain(project));}
  for(const [path,data] of files){
    const m=/^数据\/([^/]+)\/([^/]+)\.json$/.exec(path);
    if(!m||!chapter.test(m[2]))continue;
    if(m[1]==='原文'){
      const raw=json(data),blocks=Array.isArray(raw)?raw:raw?.blocks,ids=new Set();
      fail(Array.isArray(blocks)&&blocks.length>0);
      for(const block of blocks){fail(plain(block)&&typeof block.id==='string'&&/^[\p{L}\p{N}_:.\-]{1,200}$/u.test(block.id)&&!ids.has(block.id)&&['heading','paragraph','quote','list','table','caption','note','gap','figure'].includes(block.kind)&&(!Object.hasOwn(block,'text')||typeof block.text==='string'));ids.add(block.id)}
      chapters.push(m[2]);
    }else if(!reserved.has(m[1])){
      const raw=json(data);fail(plain(raw)&&Object.values(raw).every(x=>typeof x==='string'));
      editionPaths.set(m[1],(editionPaths.get(m[1])||0)+Number(Object.values(raw).some(x=>x.trim())));
    }
  }
  chapters.sort((a,b)=>a.localeCompare(b,undefined,{numeric:true}));fail(chapters.length>0,'没有找到可读的原文章节');
  const editions=[...editionPaths.keys()].sort((a,b)=>a.localeCompare(b,undefined,{numeric:true}));
  const edition=(editions.includes(project.edition)?project.edition:editions.includes(summary?.edition)?summary.edition:editions[0])||'V1';
  if(!editions.length)editions.push(edition);
  const coverPath=[...files.keys()].find(p=>/^数据\/资源\/封面\.(svg|png|jpe?g|webp)$/i.test(p));
  const languageMap=plain(project.edition_languages)?Object.fromEntries(Object.entries(project.edition_languages).filter(([k,v])=>editions.includes(k)&&typeof v==='string'&&v.length<=64)):{};
  const translation_languages=[...new Set([...editionPaths].filter(([,n])=>n).map(([e])=>languageMap[e]||project.target_language).filter(v=>typeof v==='string'&&v.length<=64))];
  const manifest={schema:1,id,edition,chapters,bytes:total,files:await Promise.all([...files].map(async([path,data])=>({path,bytes:data.byteLength,sha256:await sha(data)})))};
  const title=String(project.title||summary?.title||'未命名书籍').slice(0,480),author=String(project.author||summary?.author||'').slice(0,480);
  const record={id,summary:{...summary,id,title,author,start:chapters.includes(project.start)?project.start:chapters[0],edition,editions,source_language:project.source_language||summary?.source_language||null,translation_languages,edition_languages:languageMap,description:project.description||summary?.description||'',local:true,cover:!!coverPath,coverPath},manifest};
  return {record,files};
}
// Standard portable ZIP: no encryption, ZIP64, spanning, symlink, unsafe paths,
// duplicate files or uncontrolled expansion. Central-directory sizes are bounded.
function crc32(bytes){let c=0xffffffff;for(const b of bytes){c^=b;for(let i=0;i<8;i++)c=(c>>>1)^((c&1)?0xedb88320:0);}return (c^0xffffffff)>>>0;}
async function inflateBounded(data,n){
  const stream=new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate-raw')).getReader();
  const out=new Uint8Array(n);let pos=0;
  try{while(true){const {value,done}=await stream.read();if(done)break;fail(pos+value.length<=n,'ZIP 解压长度不符');out.set(value,pos);pos+=value.length;}fail(pos===n);return out;}
  finally{await stream.cancel().catch(()=>{});}
}
async function unzip(file){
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
  let total=0;for(const f of files){fail(f.size<=maxFile);total+=f.size;fail(total<=maxTotal,'导入文件过大');
    if(/\.zip$/i.test(f.name)&&!f.webkitRelativePath){for(const [p,b] of await unzip(f))add(p,b);}
    else add(f.webkitRelativePath||f.name,new Uint8Array(await f.arrayBuffer()));
  }
  return groups;
}
async function checkImportedManifest(raw,files){
  if(!raw)return;fail(raw.length<=MiB);const m=json(raw);fail(m?.schema===1&&Array.isArray(m.files)&&m.files.length===files.size);
  let total=0;const seen=new Set();for(const f of m.files){const b=files.get(f.path);fail(b&&!seen.has(f.path)&&b.length===f.bytes&&await sha(b)===f.sha256,'书包清单校验失败');seen.add(f.path);total+=b.length;}fail(total===m.bytes);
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
  const db=await request(opening);db.onversionchange=()=>db.close();
  const range=id=>IDBKeyRange.bound([id],[id,[]]);
  function putFiles(store,id,files){store.delete(range(id));for(const [path,bytes] of files)store.put(bytes,[id,path]);}
  const get=(store,key)=>request(db.transaction(store).objectStore(store).get(key));
  const list=store=>request(db.transaction(store).objectStore(store).getAll());
  // The browser receives only an explicit user-selected handle. Never enumerate
  // the OS or request permission during startup or on an automatic refresh.
  let directory=await get('settings','directory').catch(()=>null),directoryEpoch=0;
  const captureDestination=()=>({handle:directory,epoch:directoryEpoch});
  async function permission(handle,mode='readwrite'){try{return await handle.queryPermission({mode});}catch{return 'denied';}}
  async function directoryStatus(){
    return {configured:!!directory,name:directory?.name||'',permission:directory?await permission(directory):'prompt'};
  }
  async function setDirectory(handle){
    fail(handle?.kind==='directory'&&typeof handle.getDirectoryHandle==='function','请选择本机书库文件夹');
    fail(await permission(handle)==='granted','尚未授权访问此文件夹');
    const tx=db.transaction('settings','readwrite'),completion=done(tx);tx.objectStore('settings').put(handle,'directory');await completion;directory=handle;directoryEpoch++;
    return directoryStatus();
  }
  async function forgetDirectory(){
    const tx=db.transaction('settings','readwrite'),completion=done(tx);tx.objectStore('settings').delete('directory');await completion;directory=null;directoryEpoch++;
  }
  async function requestDirectoryAccess(){
    // Called directly by a click handler; requestPermission needs activation.
    fail(directory,'尚未选择本机文件夹');const state=await directory.requestPermission({mode:'readwrite'});
    fail(state==='granted','未获得文件夹权限，请重新选择或继续浏览器存储');return directoryStatus();
  }
  async function getChild(handle,name){
    try{return await handle.getDirectoryHandle(name);}catch(e){if(e.name==='NotFoundError'||e.name==='TypeMismatchError')return null;throw e;}
  }
  async function getFile(handle,name){
    try{return await handle.getFileHandle(name);}catch(e){if(e.name==='NotFoundError'||e.name==='TypeMismatchError')return null;throw e;}
  }
  async function readFolder(handle,dataFolder){
    // Read only the standard 数据 tree of a selected book, not sibling files,
    // and apply the same path, file count and total byte bounds as ZIP import.
    const files=new Map();let count=0,total=0;
    async function visit(dir,prefix,depth){
      fail(depth<=12,'书稿目录过深');
      for await(const [name,entry] of dir.entries()){
        if(!part(name))continue;
        const path=prefix+'/'+name;fail(pathOK(path),'文件路径无效');
        fail(++count<=maxFiles,'文件夹文件过多');
        if(entry.kind==='directory'){await visit(entry,path,depth+1);continue;}
        if(entry.kind!=='file')continue;
        const file=await entry.getFile();total+=file.size;
        fail(file.size<=maxFile&&total<=maxTotal,'书稿超过本地导入大小上限');
        files.set(path,new Uint8Array(await file.arrayBuffer()));
      }
    }
    await visit(dataFolder,'数据',1);
    const mh=await getFile(handle,'manifest.json');
    let manifest;
    if(mh){const f=await mh.getFile();fail(f.size<=MiB);manifest=new Uint8Array(await f.arrayBuffer());}
    // Incomplete app-generated write folders are never treated as raw books.
    if(/^openbook-[A-Za-z0-9_.-]{1,48}-[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(handle.name||'')&&!manifest)return null;
    return {name:handle.name,files,manifest};
  }
  async function matchingInstalled(g){
    if(!g.manifest)return null;
    const m=json(g.manifest);
    if(!safeId(m.id))return null;
    const old=await get('books',m.id);if(!old)return null;
    const pairs=x=>JSON.stringify(x.files.map(f=>[f.path,f.bytes,f.sha256]).sort((a,b)=>a[0].localeCompare(b[0])));
    return pairs(m)===pairs(old.manifest)?m.id:null;
  }
  async function syncDirectory(){
    const selected=directory;
    fail(selected&&await permission(selected,'read')==='granted','文件夹权限已失效；请重新授权');
    const results=[],skipped=[];let visited=0;
    async function ingest(book,data){
      try{
        const g=await readFolder(book,data);if(!g)return;
        await checkImportedManifest(g.manifest,g.files);
        const existing=await matchingInstalled(g);
        if(existing){results.push(existing);return;}
        const prepared=await prepareImportGroup(g.name,g);
        const tx=db.transaction(['books','files'],'readwrite'),completion=done(tx);
        tx.objectStore('books').put(prepared.record);putFiles(tx.objectStore('files'),prepared.record.id,prepared.files);await completion;
        results.push(prepared.record.id);
      }catch(error){skipped.push(String(book.name||'书稿')+': '+error.message);}
    }
    const direct=await getChild(selected,'数据');
    if(direct)await ingest(selected,direct);
    for await(const [name,handle] of selected.entries()){
      fail(++visited<=1000,'文件夹项目太多；请选择更具体的书库目录');
      if(handle.kind!=='directory'||name==='数据'||!part(name))continue;
      const data=await getChild(handle,'数据');if(data)await ingest(handle,data);
    }
    return {ids:[...new Set(results)],skipped};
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
    const folderName='openbook-'+result.record.id.slice(0,48)+'-'+crypto.randomUUID();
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
    await checkDestination();await writeFile('manifest.json',enc.encode(JSON.stringify(result.record.manifest,null,2)));
  }

  async function saveBook({id,summary={},files,destination=captureDestination()}){
    const result=await prepare(id,summary,files);const tx=db.transaction(['books','files'],'readwrite'),completion=done(tx);
    tx.objectStore('books').put(result.record);putFiles(tx.objectStore('files'),id,result.files);await completion;
    // If filesystem authorization/write fails, the already verified browser
    // copy remains available. Report the alternate destination to the caller.
    let directoryWarning='';try{await writeDirectory(result,destination);}catch(error){directoryWarning='已保存在浏览器，但未写入所选文件夹：'+error.message;}
    return directoryWarning?{...result.record.summary,directoryWarning}:result.record.summary;
  }
  async function prepareImportGroup(name,g){
    const signature=await Promise.all([...g.files].sort(([a],[b])=>a.localeCompare(b)).map(async([p,b])=>[p,await sha(b)]));
    const id='local-'+await sha(enc.encode(JSON.stringify(signature)));return prepare(id,{title:name.split('/').pop()},g.files);
  }
  async function importFiles(selected){
    const groups=await importedGroups(Array.from(selected));fail(groups.size>0,'请选择标准书目录或书籍 ZIP');const prepared=[];
    for(const [name,g] of groups){if(!g.files.size)continue;await checkImportedManifest(g.manifest,g.files);prepared.push(await prepareImportGroup(name,g));}
    fail(prepared.length>0,'没有找到标准书稿目录');const tx=db.transaction(['books','files'],'readwrite'),completion=done(tx);
    for(const {record,files} of prepared){tx.objectStore('books').put(record);putFiles(tx.objectStore('files'),record.id,files);}await completion;return prepared.map(x=>x.record.id);
  }
  return {books:async()=> (await list('books')).map(x=>x.summary),book:async id=>await get('books',id)||null,
    loadBook:async id=>{const x=await get('books',id);fail(x,'本地书籍不存在');const {summary,manifest:m}=x;return {b:{id,path:id,bytes:m.bytes},m,summary};},
    importFiles,saveBook,captureDestination,directoryStatus,setDirectory,forgetDirectory,requestDirectoryAccess,syncDirectory,readBytes:async(id,path)=>{fail(pathOK(path));const b=await get('files',[id,path]);fail(b,'本地书稿文件不存在');return new Uint8Array(b);},
    removeBook:async id=>{const tx=db.transaction(['books','files'],'readwrite'),completion=done(tx);tx.objectStore('books').delete(id);tx.objectStore('files').delete(range(id));await completion;},
    subscriptions:()=>list('subscriptions'),addSubscription:async(name,url)=>{const normalized=canonicalSubscription(url),id=await sha(enc.encode(normalized)),row={id,name:String(name||new URL(normalized).hostname).slice(0,160),url:normalized,kind:'custom'};const tx=db.transaction('subscriptions','readwrite'),completion=done(tx);tx.objectStore('subscriptions').put(row);await completion;return row;},
    removeSubscription:async id=>{const tx=db.transaction('subscriptions','readwrite'),completion=done(tx);tx.objectStore('subscriptions').delete(id);await completion;},close:()=>db.close()};
}
