'use strict';
// Native IPC is fail-closed. Catalog capability is confirmed by the native
// server response, not by query parameters or browser storage.
const ipcLab = (location.protocol === 'openbook-app:' && location.hostname === 'reader') ||
  (location.protocol === 'https:' && location.hostname === 'appassets.androidplatform.net');
let nativeCatalogEnabled = false;
if (ipcLab) {
  document.documentElement.classList.add('ipc-lab');
  // Only the ZIP picker is wired to a user-authorized system action.
  document.querySelectorAll('input[type=file]:not(#nativeZip)').forEach(input=>{input.disabled=true;});
  document.addEventListener('click',event=>{
    if(event.target instanceof Element&&!nativeCatalogEnabled&&event.target.closest('#sourcesButton,#sourcesDialog')){
      event.preventDefault();event.stopImmediatePropagation();
    }
    if(event.target instanceof Element&&event.target.closest('input[type=file]:not(#nativeZip),#account,#reviewButton')) {
      event.preventDefault();event.stopImmediatePropagation();
    }
  },true);
  for (const type of ['dragover','drop']) document.addEventListener(type,event=>{
    event.preventDefault();event.stopImmediatePropagation();
  },true);
  document.addEventListener('paste',event=>{
    if(event.clipboardData?.files?.length){event.preventDefault();event.stopImmediatePropagation();}
  },true);
}
const $=s=>document.querySelector(s);
function el(tag,text,cls){
  const node=document.createElement(tag);
  if(text!=null)node.textContent=text;
  if(cls)node.className=cls;
  return node;
}
let loginForAdmin=false;
let admin=false, library=[],ticket=0,timer,shelfOffline=false,directView=false,renderedHash=null;
let savedBooks=new Set();
const offlineRefreshing=new Map();
const offlinePending=new Set();
let folderConfigured=false;
function pref(key){try{return localStorage.getItem(key)}catch{return null}}
function rememberPref(key,value){try{localStorage.setItem(key,value)}catch{}}
let einkMode=pref('obl.eink')==='1';
let einkPaginate=pref('obl.einkPaginate')!=='0';
function applyEinkMode(){
  document.documentElement.classList.toggle('eink-mode',einkMode);
  document.documentElement.classList.toggle('eink-paginated',einkMode&&einkPaginate);
  const toggle=$('#einkToggleReader'), mode=$('#einkScrollToggle');
  toggle.setAttribute('aria-pressed',String(einkMode));
  toggle.textContent=einkMode?'开启':'关闭';
  $('#einkScrollSetting').hidden=!einkMode;
  mode.setAttribute('aria-pressed',String(einkPaginate));
  mode.textContent=einkPaginate?'点击翻页':'连续滚动';
  if(typeof Reader!=='undefined'&&typeof Reader.syncEink==='function'){
    Reader.syncEink(einkMode,einkPaginate);
  }
}
function toggleEinkMode(){
  einkMode=!einkMode;
  rememberPref('obl.eink',einkMode?'1':'0');
  applyEinkMode();
}
function toggleEinkPagination(){
  einkPaginate=!einkPaginate;
  rememberPref('obl.einkPaginate',einkPaginate?'1':'0');
  applyEinkMode();
}

// The origin marker is not a valid paragraph ID, so old deep links remain
// unambiguous. New links keep the clicked shelf's actual source across chapters.
const url=(b,c,origin)=>'#/read/'+b+'/'+c+(origin==='public'||origin==='private'?'/~'+origin:'');
// An offline snapshot still answers the site's public chapter URLs. A
// directory copy is an independent private book even if its ID is identical.
const bookOrigin=b=>b.local?'private':'public';
function readRoute(hash){
  const [,kind,id,cid,marker,tail]=hash.split('/');
  const origin=marker==='~public'?'public':marker==='~private'?'private':null;
  return {kind,id,cid,origin,jump:origin?tail:marker};
}
function visibleBook(id,origin){
  const matches=library.filter(b=>b.id===id||b.legacyId===id);
  const wanted=origin||(shelf==='local'?'private':'public');
  return matches.find(b=>bookOrigin(b)===wanted)||(!origin?matches[0]:undefined);
}
function notifyAiState(){
  window.dispatchEvent(new CustomEvent('openbook:state',{detail:{books:library.slice(),shelf,admin}}));
}
window.OpenBookShelf={
  getBooks:()=>library.slice(),
  getShelf:()=>shelf,
  isAdmin:()=>admin,
  aiUnavailableReason:()=>{
    if(fromShared||serverState.shared_library===true)return '此共享书架仅供阅读。请在本机阅读器使用 AI 伴读。';
    if(shelfOffline)return '当前处于离线状态。联网后可使用 AI 伴读。';
    if(publicRead)return '当前是公开阅读页面。请在本机阅读器使用 AI 伴读。';
    if(serverState.ai_available===false)return '此部署尚未启用 AI 伴读。';
    return '';
  },
  notify:message
};
function message(text){
  $('#notice').textContent=text;$('#notice').hidden=false;
  clearTimeout(timer);timer=setTimeout(()=>$('#notice').hidden=true,2900);
}
// Only this explicit route reads registered external sources. The normal
// authenticated reader keeps its original API and CSP.
const publicRead = location.pathname === '/public-read';
const sourceParams=new URLSearchParams(location.search);
const fromShared=publicRead&&sourceParams.get('shared')==='1';
const sourcePrefKey='obl.publicSource';
const savedPublicSource=()=>{
  const id=pref(sourcePrefKey);
  return /^[a-f0-9]{64}$/.test(id||'')?id:null;
};
const chosenSource=sourceParams.get('source')||(!fromShared?savedPublicSource():null);
function sharedShelfUrl(source){
  const url=new URL(location.href);
  url.pathname='/public-read';url.hash='';
  url.searchParams.set('shared','1');
  if(source)url.searchParams.set('source',source);
  else url.searchParams.delete('source');
  return url;
}
let remoteReader, localReader, browserLocal, browserMode=false, serverState={books:[]};
let remoteError=null,directCatalogFallback=false,remoteLiveOnly=fromShared,publicDeferred=false,usingSiteFallback=false;
// Shared-site bootstrap must not depend on a private database or remote source.
const withDeadline=(work,ms,label)=>{let timer;return Promise.race([work,new Promise((_,reject)=>{
  timer=setTimeout(()=>reject(Error(label)),ms);
})]).finally(()=>clearTimeout(timer))};
let sharedPrivateStatus='',sharedProbe=null;
const sourceModule=()=>import('/web/public-source-reader.js?v=27');
function browserApi(){
  if(ipcLab)return Promise.resolve(null);
  if(!browserLocal){
    const opening=withDeadline(import('/web/browser-library.js?v=15').then(m=>m.openBrowserLibrary()),4000,'本机书库存储暂不可用')
      .catch(()=>{if(browserLocal===opening)browserLocal=null;return null});
    browserLocal=opening;
  }
  return browserLocal;
}
const readerApi=()=>{
  if(!remoteReader){
    const liveOnly=remoteLiveOnly;
    const pending=browserApi().then(async local=>(await sourceModule()).openPublicShelf(local,{
      liveOnly,chosen:chosenSource,onSourceChange:id=>rememberPref(sourcePrefKey,id)
    })).catch(e=>{if(remoteReader===pending)remoteReader=null;throw e});
    remoteReader=pending;
  }
  return remoteReader;
};
const localReaderApi=()=>localReader ||= browserApi().then(async local=>(await sourceModule()).openPublicShelf(local,{onlyLocal:true})).catch(e=>{localReader=null;throw e});
const readerFor=origin=>origin==='private'?localReaderApi():readerApi();
function requestForBook(book){
  // Capture the chosen reader now. Late chapter/reference requests from the
  // previous view must not consult a newly selected shelf or source.
  const reader=book.browser?readerFor(bookOrigin(book)):null;
  return path=>reader?reader.then(r=>r.request(path)):serverApi(path);
}
const previewObserver=new IntersectionObserver(entries=>{
  for(const {target:img,isIntersecting} of entries){
    if(!isIntersecting)continue;
    previewObserver.unobserve(img);
    if(!img.isConnected)continue;
    readerFor(img.dataset.origin).then(reader=>reader.preview(img.dataset.book)).then(blob=>{
      if(!img.isConnected)return;
      const src=URL.createObjectURL(blob),release=()=>URL.revokeObjectURL(src);
      img.addEventListener('load',release,{once:true});img.addEventListener('error',release,{once:true});img.src=src;
    }).catch(()=>img.onerror());
  }
});
async function serverApi(path,method='GET',data,signal){
  const controller=path==='books'&&method==='GET'?new AbortController():null;
  const timeout=controller&&setTimeout(()=>controller.abort(),8000);
  try{
    const resp=await OpenBookTransport.request('/api/'+path,{method,headers:{'Content-Type':'application/json','X-OBL':'1'},body:data?JSON.stringify(data):undefined,cache:'no-store',signal:controller?.signal||signal});
    const result=await resp.json().catch(()=>({}));
    if(!resp.ok)throw Error(typeof result.detail==='string'?result.detail:'请求失败，请刷新重试');
    return result;
  }finally{if(timeout)clearTimeout(timeout);}
}
async function api(path,method='GET',data){
  if(method==='GET'&&path.startsWith('book/')){
    const id=path.split('/')[1].split('?')[0];
    const route=readRoute(location.hash);
    const selected=visibleBook(id,route.id===id?route.origin:null);
    if(selected?.browser)return requestForBook(selected)(path);
  }
  if(publicRead&&method!=='GET')throw Error('公开书库只读');
  return serverApi(path,method,data);
}
async function sharedSourcePicker(local,stillCurrent=()=>true,verifiedSources){
  const select=$('#publicSourcePicker');
  const auto='local-shared';
  if(local){
    let sources=verifiedSources||await (await sourceModule()).officialSources();
    if(!stillCurrent())return;
    if(!verifiedSources&&sharedProbe?.reader)sources=sharedProbe.reader.sources;
    const shared=publicRead||serverState.shared_library===true;
    select.replaceChildren(new Option(shared?'自动（本站优先）':'本站书库',auto),...sources.map(source=>new Option('订阅：'+source.name+(source.kind==='custom'?'（非官方）':''),source.id)));
    if(chosenSource&&!sources.some(source=>source.id===chosenSource))select.add(new Option('已选订阅源（暂不可用）',chosenSource));
    if(chosenSource)select.value=chosenSource;
    select.title='';
    select.onchange=()=>{
      if(select.value===auto){
        rememberPref(sourcePrefKey,'auto');
        location.assign('/');
        return;
      }
      rememberPref(sourcePrefKey,select.value);
      if(shared)location.assign(sharedShelfUrl(select.value));
      else location.assign('/?source='+encodeURIComponent(select.value));
    };
  }else if(fromShared&&!Array.from(select.options).some(o=>o.value===auto)){
    const previous=select.onchange;
    select.prepend(new Option('自动（本站优先）',auto));
    if(!chosenSource)select.value=auto;
    select.onchange=event=>{
      if(select.value===auto){
        rememberPref(sourcePrefKey,'auto');
        const url=new URL(location.href);
        url.pathname='/';url.hash='';url.searchParams.delete('shared');url.searchParams.delete('source');
        location.assign(url);
      }else previous?.call(select,event);
    };
  }
}
async function fromThisDevice(books,browser,knownFolder){
  const folder=knownFolder??await browser?.directoryStatus().catch(()=>null);
  return books.filter(b=>folder?.indexedReadable!==true||!b.local||b.storage==='folder').map(b=>({...b,browser:true}));
}
async function browserCopies(strict=false){
  const browser=await browserApi();
  if(strict&&!browser)throw Error('本机书库存储暂不可用');
  const copies=((await (strict?browser.books():browser?.books().catch(()=>[])))||[]).map(b=>({...b,local:true}));
  const folder=await browser?.directoryStatus().catch(()=>null);
  const books=await fromThisDevice(copies,browser,folder);
  return strict?{books,configured:!!folder?.configured,partial:folder?.configured===true&&folder.indexedReadable!==true}:books;
}
function validShelf(data){return data&&Array.isArray(data.books)&&data.books.every(b=>b&&typeof b.id==='string'&&typeof b.title==='string');}
async function lookupSharedSite(){
  if(!fromShared)return;
  try{
    const state=await serverApi('books');
    if(validShelf(state))return state;
  }catch{/* The server is also unavailable; keep the private shelf. */}
}
const publicSiteBooks=state=>state.books.filter(book=>book.public===true&&!book.local);
const cachedSiteBooks=state=>state?.offline===true?state.books.filter(b=>!b.local).map(b=>({...b,offlineSaved:true})):[];
const isLiveSharedSite=state=>state?.shared_library===true&&state.offline!==true;
// Shared readers and standalone published sites both have a live local catalog.
// Only the former must drop login, review and private server metadata.
const hasSiteShelf=state=>isLiveSharedSite(state)||(
  !!state&&!state.offline&&!state.direct_view&&!state.library_downloads&&
  state.books.some(b=>b.public===true&&!b.local)
);
function sharedSiteShelf(state,privateOnly=false){
  const readOnly=publicRead||isLiveSharedSite(state);
  serverState=readOnly?{...state,books:publicSiteBooks(state),admin:false,personal_local:false}:state;
  const siteBooks=readOnly?serverState.books:state.books.filter(b=>!b.local&&(b.public||state.admin));
  browserMode=true;publicDeferred=privateOnly&&!!chosenSource&&sharedProbe?.id!==chosenSource;remoteError=null;
  // Keep the published LAN catalog usable even while a preferred subscription
  // is probing or the browser's private database is blocked.
  const route=readRoute(location.hash),siteReadId=route.kind==='read'?route.id:null;
  const reader=(!siteReadId||route.origin==='private'||!siteBooks.some(b=>b.id===siteReadId))&&sharedProbe?.id===chosenSource&&sharedProbe.reader;
  usingSiteFallback=!!chosenSource&&!reader;
  sharedPrivateStatus='loading';
  if(reader){remoteReader=Promise.resolve(reader);reader.activate?.().catch(()=>{});}
  return {...serverState,shared_live:true,books:reader?reader.publicBooks.map(b=>({...b,browser:true})):siteBooks};
}
function probeSharedSource(){
  if(!chosenSource)return Promise.resolve(null);
  if(sharedProbe?.id===chosenSource)return sharedProbe.promise;
  const probe={id:chosenSource,reader:null};
  sharedProbe=probe;
  const deadline=Date.now()+12000;
  probe.promise=withDeadline((async()=>{
    // A blocked private store must not stall even an explicit public probe.
    const local=await withDeadline(browserApi(),1500,'本机书库存储暂不可用').catch(()=>null);
    const reader=await (await sourceModule()).openPublicShelf(local,{
      liveOnly:true,chosen:probe.id,probeDeadline:deadline,deferPicker:true,
      useRegistry:!publicRead&&!serverState.shared_library
    });
    if(reader.error)throw reader.error;
    return reader;
  })(),12500,'订阅源暂不可用').then(reader=>{probe.reader=reader;return reader},error=>{probe.error=error;return null});
  return probe.promise;
}
async function hydrateSharedSite(current,requestedHash,kind,id,origin){
  const stillCurrent=()=>current===ticket&&requestedHash===location.hash&&hasSiteShelf(serverState);
  const visibleShelf=()=>kind!=='read'&&!$('#shelf').hidden;
  const privateLoad=withDeadline(browserCopies(true),5000,'读取本机书库超时').catch(error=>({error,books:[]}));
  const wantedOrigin=origin||(shelf==='local'?'private':'public');
  const direct=()=>!!visibleBook(id,wantedOrigin);
  // Private shelf and private deep links must not initiate a WAN request.
  const wantsPublic=kind==='read'?!direct()&&(origin==='public'||!origin&&shelf!=='local'):shelf==='catalog';
  const remoteLoad=wantsPublic?probeSharedSource():Promise.resolve(null);
  const applyPrivate=result=>{
    if(!stillCurrent())return;
    sharedPrivateStatus=result.error?'unavailable':result.partial?'partial':'';
    if(!result.error)folderConfigured=result.configured;
    library=[...library.filter(b=>!b.local),...result.books.filter(b=>b.local)];
    if(visibleShelf())drawShelf();
  };
  const applyRemote=reader=>{
    if(!reader||!stillCurrent())return;
    usingSiteFallback=false;remoteError=null;remoteReader=Promise.resolve(reader);
    reader.activate?.().catch(()=>{});
    library=[...reader.publicBooks.map(b=>({...b,browser:true})),...library.filter(b=>b.local)];
    sharedSourcePicker(true,stillCurrent,reader.sources).then(()=>{if(stillCurrent()&&visibleShelf())drawShelf()}).catch(()=>{});
    if(visibleShelf())searchShelf();
  };
  // A direct deep link not present on the site may refer to a private copy or
  // the chosen subscription. Only that unresolved read waits for those sources.
  if(kind==='read'){
    if(!direct()){
      applyPrivate(await privateLoad);
      if(!direct())applyRemote(await remoteLoad);
    }else privateLoad.then(applyPrivate);
    return;
  }
  const updatePicker=sources=>sharedSourcePicker(true,stillCurrent,sources).then(()=>{
    if(stillCurrent()&&visibleShelf())drawShelf();
  }).catch(()=>{});
  updatePicker(sharedProbe?.reader?.sources);
  // Opening the shelf should never need a WAN lookup. Custom subscriptions
  // and the last known registry can be listed independently of live catalogs.
  {
    Promise.all([sourceModule(),browserApi()]).then(([m,local])=>m.siteSources(local))
      .then(sources=>{if(stillCurrent())updatePicker(sources)}).catch(()=>{});
  }
  privateLoad.then(applyPrivate);
  remoteLoad.then(reader=>{
    if(!stillCurrent())return;
    if(reader)applyRemote(reader);
    else if(chosenSource&&visibleShelf())drawShelf();
  });
}
async function getState(privateOnly){
  if(ipcLab){
    serverState=await serverApi('books');
    if(!validShelf(serverState))throw Error('实验书架目录无效');
    nativeCatalogEnabled=serverState.personal_local===true&&serverState.library_downloads===true;
    document.documentElement.classList.toggle('ipc-native-catalog',nativeCatalogEnabled);
    document.documentElement.classList.toggle('ipc-companion',nativeCatalogEnabled&&serverState.ai_available===true);
    browserMode=false;
    return {...serverState,admin:false,review_available:false,library_downloads:nativeCatalogEnabled};
  }
  publicDeferred=privateOnly;
  usingSiteFallback=false;
  sharedPrivateStatus='';
  // Explicit shared-source links still verify and display the same LAN site
  // first. Do not redirect or wait on Internet/DNS before exposing its catalog.
  const shared=fromShared?await lookupSharedSite():null;
  if(hasSiteShelf(shared))return sharedSiteShelf(shared,privateOnly);
  if(publicRead&&privateOnly){
    browserMode=true;
    return {books:await withDeadline(browserCopies(),4500,'读取本机书库超时').catch(()=>[]),direct_view:true};
  }
  let serverUnavailable=false;
  try{
    serverState=publicRead?{books:[],personal_local:false}:await serverApi('books');
    if(!validShelf(serverState))throw Error('书架目录无效');
    serverUnavailable=!publicRead&&serverState.offline===true;
    if(hasSiteShelf(serverState))return sharedSiteShelf(serverState,privateOnly);
  }catch{serverUnavailable=true;serverState={books:[],personal_local:false,offline:true}}
  // Only live public data qualifies as a fallback. SW responses contain saved
  // snapshots, not a reachable public source, and remain visible in private.
  if(serverUnavailable){
    const offlineCopies=cachedSiteBooks(serverState);
    const link=readRoute(location.hash);
    if(privateOnly||link.kind==='read'&&offlineCopies.some(b=>b.id===link.id)){
      browserMode=true;
      return {...serverState,admin:false,direct_view:true,books:[...offlineCopies,...await browserCopies()]};
    }
    const liveOnly=!chosenSource;
    if(remoteLiveOnly!==liveOnly||!location.hash.startsWith('#/read/'))remoteReader=null;
    remoteLiveOnly=liveOnly;
    browserMode=true;serverState={...serverState,admin:false,offline:true,library_downloads:false,personal_local:false};
    try{
      const reader=await readerApi(),state=await reader.request('books');remoteError=reader.error;
      await sharedSourcePicker(true);
      if(remoteError)remoteReader=null;
      return {...serverState,direct_view:true,books:[...offlineCopies,...await fromThisDevice(state.books.filter(b=>!liveOnly||!remoteError||b.local),await browserApi())]};
    }catch(e){remoteError=e;remoteReader=null;await sharedSourcePicker(true);return {...serverState,direct_view:true,books:[...offlineCopies,...await browserCopies()]};}
  }
  const local=serverState.personal_local===true||(serverState.personal_local===undefined&&['localhost','127.0.0.1','[::1]'].includes(location.hostname)&&(serverState.library_downloads===true||serverState.direct_view===true));
  browserMode=publicRead||!serverState.library_downloads||directCatalogFallback;
  let personal=serverState.books.filter(b=>local?b.local:!b.local&&(b.public||serverState.admin));
  const browser=await browserApi();
  const localBooks=await browser?.books().catch(()=>[])||[];
  const folder=await browser?.directoryStatus().catch(()=>null);
  const selected=folder?.indexedReadable===true;
  folderConfigured=!!folder?.configured;
  if(selected)personal=[];
  const siteBooks=serverState.books.filter(b=>!b.local&&(b.public||serverState.admin));
  const serverBooks=[...personal,...siteBooks.filter(b=>!personal.includes(b))];
  if(!browserMode||privateOnly){
    return {...serverState,books:[...serverBooks,...await fromThisDevice(localBooks,browser,folder)]};
  }
  // On the LAN, an automatic selection uses the site before probing Git.
  // Standalone explicit subscriptions retain their cached-reading behavior.
  const automaticSite=fromShared&&!chosenSource?shared:null;
  if(isLiveSharedSite(automaticSite)){
    remoteError=null;
    await sharedSourcePicker(true);
    return sharedSiteShelf(automaticSite,privateOnly);
  }
  const liveOnly=fromShared||(!chosenSource&&!publicRead);
  if(remoteLiveOnly!==liveOnly||(liveOnly&&!location.hash.startsWith('#/read/')))remoteReader=null;
  remoteLiveOnly=liveOnly;
  let remoteBooks;
  try{
    const reader=await readerApi();
    remoteBooks=(await reader.request('books')).books;remoteError=reader.error;
  }catch(e){remoteError=e;}
  await sharedSourcePicker(false);
  if(!remoteError)return {...serverState,direct_view:true,books:[...serverBooks,...await fromThisDevice(remoteBooks,browser)]};
  remoteReader=null;
  const fallbackSite=automaticSite||shared||await lookupSharedSite();
  if(isLiveSharedSite(fallbackSite))return sharedSiteShelf(fallbackSite,privateOnly);
  return {...serverState,direct_view:true,books:[...serverBooks,...cachedSiteBooks(fallbackSite),...await browserCopies()]};
}
window.openDirectCatalogFallback=async()=>{if(ipcLab||directCatalogFallback)return;directCatalogFallback=true;await route();};
const coverPatterns=[];
// Site imports can share the same default color. Keep a book's jacket
// independent of its position, current filters, and the number of other books.
function jacket(book){
  let seed=2166136261;
  for(const ch of (book.title||book.id).normalize('NFC'))seed=Math.imul(seed^ch.codePointAt(0),16777619);
  return [(seed>>>8)&7,(seed>>>16)&7];
}
function art(index){
  if(coverPatterns[index])return coverPatterns[index].cloneNode(true);
  const ns='http://www.w3.org/2000/svg',svg=document.createElementNS(ns,'svg');
  svg.setAttribute('viewBox','0 0 240 180');svg.setAttribute('fill','none');
  svg.setAttribute('stroke','#f3e2ba');svg.setAttribute('stroke-width','.85');
  const p=document.createElementNS(ns,'path'),lines=[];
  for(let i=0;i<18;i++){
    const r=70-i*3.2;
    const x=46+i*8.7,y=20+i*8;
    const shapes=[
      'M'+(126+i*2-r)+' 89a'+r+' '+r+' 0 1 0 '+(r*2)+' 0a'+r+' '+r+' 0 1 0 '+(-r*2)+' 0',
      'M-10 '+(65+i*5)+' Q95 '+(-25+i*3)+' 125 '+(94+i*2)+' T260 '+(32+i*7),
      'M'+(45+i*3)+' '+(145-i*5)+' L'+(128+i*2)+' '+(15+i*3)+' L'+(212-i*4)+' '+(145-i*2)+' Z',
      'M'+(54+i*5)+' 158V88 Q'+(54+i*5)+' '+(23+i*2)+' 124 '+(23+i*2)+' T'+(194-i*2)+' 88V158',
      // Folded diamond, crossing waves, spindle and ruled vault.
      `M${120+i*2} ${14+i*4} L${202-i*5} ${90+i*2} L${120-i*2} ${166-i*4} L${38+i*5} ${90-i*2} Z`,
      `M-4 ${y} C70 180 164 0 244 ${180-y}`,
      `M120 14 C${10+i*10} ${52+i*4} ${10+i*10} ${128-i*4} 120 166 C${230-i*10} ${128-i*4} ${230-i*10} ${52+i*4} 120 14Z`,
      `M${x} 157 Q${45+i*2} ${14+i*3} ${194-i*3} 22 Q${195-i*2} ${14+i*3} ${240-x} 157`
    ];
    lines.push(shapes[index]);
  }
  p.setAttribute('d',lines.join(' '));svg.append(p);
  coverPatterns[index]=svg;
  return svg.cloneNode(true);
}
let shelf='local', libraryDownloadEnabled=false, shelfInitialized=false;
function selectShelf(next){shelf=next;rememberPref('obl.shelf',shelf);}
let favorites={};
try{favorites=JSON.parse(pref('obl.favorites')||'{}')||{}}catch{}
function isFavorite(id){return Object.hasOwn(favorites,id)}
function favoriteButton(book){
  const button=el('button',null,'favorite-book');
  button.type='button';
  function update(){
    const saved=isFavorite(book.id);
    button.textContent=saved?'★':'☆';
    button.title=saved?'取消收藏':'收藏';
    button.setAttribute('aria-label',book.title+' · '+button.title);
    button.setAttribute('aria-pressed',String(saved));
  }
  button.onclick=()=>{
    const {id,title,author}=book;
    if(isFavorite(id))delete favorites[id];
    else favorites[id]={id,title,author,wasLocal:!!book.local,start:book.start,edition:book.edition,source:book.sourceCatalog,
      public_source:book.public_source,source_language:book.source_language,translation_languages:book.translation_languages,
      cover:!!book.cover&&!book.browser&&!book.local,remote:!!book.browser&&!book.local?chosenSource:null};
    rememberPref('obl.favorites',JSON.stringify(favorites));
    if(shelf==='local'&&folders.showStars()&&!isFavorite(id))drawShelf();
    else {
      update();
      if(shelf==='local')folders.sync(true,Object.keys(favorites).length);
    }
  };
  update();
  return button;
}
function editionOf(book){
  const saved=Reader.preferredEdition(book.id);
  // Subscription summaries may omit editions. The manifest validates the saved choice on open.
  return saved&&(book.browser&&directView||book.editions?.includes(saved))?saved:book.edition;
}
const normalizeTerm=value=>String(value??'').normalize('NFKC').toLowerCase().trim();
const privateKey=book=>'obl.privateTags.'+JSON.stringify([!!book.local,book.id]);
function privateTags(book){
  try{
    const tags=JSON.parse(pref(privateKey(book))||'[]');
    return Array.isArray(tags)?tags.filter(tag=>typeof tag==='string').slice(0,12):[];
  }catch{return []}
}
const relatedTerms = [
  ['画画','学画','绘画','插画','原画','概念设计'],
  ['精神分析','心理分析','无意识','潜意识'],
  ['奇幻','魔幻','幻想小说'],
  ['德国古典哲学','德国观念论','德国唯心主义'],
  ['编程','程序员','计算机','软件开发'],
  ['访谈','采访','对谈'],
  ['传记','自传','回忆录'],
  ['语法','文法'],
];
function shelfMatcher(query,selected){
  const terms=query.split(/[\s,，、]+/).filter(Boolean).map(word=>{
    const term=word.replace(/^(?:我想|想要|想|找|看|读|学|一本|有关|关于|推荐|几本|了解)+/,'')
      .replace(/(?:的书籍|的书|相关的书|的作品|方面的书|入门|[？?])+$/,'');
    const related=relatedTerms.find(group=>group.includes(term));
    return [...new Set([word,term,...(related||[])].filter(Boolean))];
  });
  return book=>{
    let fields;
    if(selected==='title')fields=[book.title];
    else if(selected==='author')fields=[book.author];
    else if(selected==='source')fields=[book.library_source,book.public_source];
    else{
      fields=[...(book.public_tags||[]),...privateTags(book)];
      if(selected!=='tags')fields.push(book.title,book.author,book.library_source,book.public_source);
    }
    const normalized=fields.map(normalizeTerm);
    return terms.every(group=>group.some(word=>normalized.some(field=>field.includes(word))));
  };
}
const searchScope=()=>$('#searchField').value;
const semanticActive=()=>$('#semanticSearch').checked&&['all','content'].includes(searchScope())&&canSearchSemantic();
function resetShelfFilters(){
  $('#searchField').value='all';
  $('#searchLanguage').value='';
  $('#semanticSearch').checked=false;
  showShelfFilters();
}
function showShelfFilters(){
  const field=$('#searchField'),language=$('#searchLanguage').value;
  const filters=[field.value!=='all'&&field.selectedOptions[0].textContent,
    language&&BookLanguages.label(language),semanticActive()&&'语义'].filter(Boolean);
  $('#advancedSearch>summary span').textContent=filters.join(' · ')||'更多';
  $('#clearFilters').hidden=!filters.length;
}
function canSearchContent(){
  return !publicRead&&!shelfOffline&&library.some(b=>!b.browser&&!b.offlineSaved&&!b.unavailable&&!!b.local===(shelf==='local'));
}
function canSearchSemantic(){
  return canSearchContent()&&shelf==='catalog'&&!serverState.shared_library&&serverState.books.some(b=>b.public&&!b.local);
}
let searchTimer,searchController,searchIds=[],contentHits=new Map(),contentStatus='';
function searchShelf(){
  clearTimeout(searchTimer);
  searchController?.abort();
  searchController=null;
  searchIds=[];contentHits.clear();contentStatus='';
  if(!canSearchContent()&&$('#searchField').value==='content')$('#searchField').value='all';
  const query=$('#search').value.trim();
  const field=searchScope(),content=field==='content';
  const semantic=semanticActive();
  showShelfFilters();
  const run=!!query&&Array.from(query).length<=500&&(content||semantic);
  if(content&&query)contentStatus=run?'正在搜索内容…':'搜索词过长';
  if(run)searchController=new AbortController();
  drawShelf();
  if(!run)return;
  const {signal}=searchController;
  const params=new URLSearchParams({field,shelf:shelf==='local'?'local':'site',q:query});
  searchTimer=setTimeout(async()=>{
    try{
      const request=mode=>serverApi('search?'+params+'&mode='+mode,'GET',undefined,signal);
      let result;
      if(semantic){
        try{
          const status=await serverApi('search/status','GET',undefined,signal);
          if(status.enabled){
            const matches=await request('semantic');
            if(!content||matches.hits?.length||matches.index_status?.ready!==false)result=matches;
          }
        }catch(error){if(!content||signal.aborted)throw error;}
      }
      if(content&&!result)result=await request('exact');
      if(signal.aborted||$('#shelf').hidden||!result)return;
      searchIds=Array.isArray(result.matched_book_ids)?result.matched_book_ids:[];
      if(content)for(const hit of result.hits||[]){if(!contentHits.has(hit.book_id)&&hit.chapter_id)contentHits.set(hit.book_id,hit);}
      contentStatus='';
      drawShelf();
    }catch{if(content&&!signal.aborted){contentStatus='内容搜索暂不可用';drawShelf();}}
    finally{if(!signal.aborted){searchController=null;restoreShelfAnchor();}}
  },350);
}
function bookRank(book,query){
  const title=normalizeTerm(book.title),author=normalizeTerm(book.author);
  if(title===query)return 0;
  if(title.includes(query)||author.includes(query))return 1;
  return 2;
}
function syncLanguageFilter(books,listed=[]){
  const select=$('#searchLanguage'),old=select.value;
  const langs=new Set(listed);
  for(const book of books){
    const {source,translations}=BookLanguages.catalog(book);
    if(source)langs.add(source);
    translations.forEach(x=>langs.add(x));
  }
  const choices=['',...[...langs].sort((a,b)=>BookLanguages.full(a).localeCompare(BookLanguages.full(b),'zh-CN'))];
  if(choices.join('|')!==[...select.options].map(x=>x.value).join('|')){
    select.replaceChildren();
    for(const lang of choices){const o=document.createElement('option');o.value=lang;o.textContent=lang?BookLanguages.full(lang):'不限';select.append(o);}
    select.value=choices.includes(old)?old:'';
  }
  select.disabled=choices.length===1;
  if(old!==select.value)showShelfFilters();
  return select.value;
}
function bookCard(b,{catalog=false,coverUrl}={}){
  const [color,motif]=jacket(b);
  const card=el(catalog?'li':'section',null,'card'),a=el(catalog||b.unavailable?'div':'a',null,'book-link');
  card.dataset.bookId=b.id;
  const cover=el('div',null,'cover cloth'+color);
  cover.setAttribute('aria-hidden','true');
  if(!catalog&&!b.unavailable)a.href=url(b.id,pref('obl.chapter.'+b.id)||b.start,bookOrigin(b));
  const fallback=()=>{
    const title=el('strong',b.title);
    const length=[...b.title].reduce((n,c)=>n+(/[^\x00-\xff]/.test(c)?1:.56),0);
    if(length>11)title.className=length>17?'long':'medium';
    cover.replaceChildren(title,art(motif),el('small',b.author));
  };
  if(b.cover){
    const img=el('img');img.alt='';img.loading='lazy';img.decoding='async';
    img.onerror=fallback;
    if(b.browser){img.dataset.origin=bookOrigin(b);previewObserver.observe(img);}
    else img.src=coverUrl||'/api/book/'+encodeURIComponent(b.id)+'/cover';
    img.dataset.book=b.id;
    cover.append(img);
  }else fallback();
  const meta=el('div',null,'meta');
  if(b.author){const author=el('span',b.author,'book-author');author.title=b.author;meta.append(author);}
  const preferred=$('#searchLanguage').value||'zh';
  const condensed=BookLanguages.cardText(b,2,preferred);
  if(condensed.text){
    const langs=el('span',null,'book-languages');
    const label=el('span',condensed.text,'language-label');
    langs.title=condensed.full;label.setAttribute('aria-label',condensed.full);
    langs.append(label);
    if(condensed.extra){
      const toggle=el('button','+'+condensed.extra,'language-more');
      toggle.type='button';toggle.setAttribute('aria-expanded','false');
      toggle.setAttribute('aria-label','展开语言：'+condensed.full);
      toggle.onclick=()=>{
        const open=toggle.getAttribute('aria-expanded')==='true';
        toggle.setAttribute('aria-expanded',String(!open));langs.classList.toggle('expanded',!open);
        label.textContent=open?condensed.text:BookLanguages.cardText(b,Infinity,preferred).text;
        toggle.textContent=open?'+'+condensed.extra:'收起';
        toggle.setAttribute('aria-label',open?'展开语言：'+condensed.full:'收起语言');
      };
      langs.append(toggle);
    }
    meta.append(langs);
  }
  const title=el('h3',b.title);title.title=b.title;
  a.append(cover,title);card.append(a,meta);
  return card;
}
const isOwned=book=>book.local||book.offlineSaved||savedBooks.has(book.id);
function createShelfFolders(){
  const bar=$('#privateFolders'),filter=$('#folderFilter'),dialog=$('#folderDialog'),choice=$('#folderChoice'),name=$('#folderName');
  let data;
  try{data=JSON.parse(pref('obl.folders'))}catch{}
  const paths=new Set(Array.isArray(data?.paths)?data.paths.filter(p=>typeof p==='string'):[]);
  const members=new Map(Object.entries(data?.members||{}));
  const open=new Set();
  let mode=pref('obl.privateView')||'local',book=null,editing='';
  const grouped=()=>mode==='author'||mode==='language';
  const path=()=>mode.startsWith('/')?mode.slice(1):'';
  const matches=(item,parent)=>item===parent||item?.startsWith(parent+'/');
  const sorted=()=>[...paths].sort((a,b)=>a.localeCompare(b,'zh'));
  const options=()=>sorted().map(p=>new Option(p.replaceAll('/',' › '),'/'+p));
  function select(next){
    mode=next;rememberPref('obl.privateView',mode);
    $('#search').value='';resetShelfFilters();searchShelf();
  }
  function commit(next){
    rememberPref('obl.folders',JSON.stringify({paths:[...paths],members:Object.fromEntries(members)}));
    dialog.close();select(next);
  }
  function show(b=null,previous=''){
    book=b;editing=previous;
    $('#folderTitle').textContent=b?b.title:previous?'编辑文件夹':'新建文件夹';
    $('#deleteFolder').hidden=!previous;
    choice.hidden=!b;
    choice.replaceChildren(new Option('不分类',''),...options(),new Option('新建文件夹…','new'));
    choice.value=b&&members.has(b.id)?'/'+members.get(b.id):b&&!paths.size?'new':'';
    name.value=previous;choice.onchange=()=>{name.hidden=!!book&&choice.value!=='new';name.required=!name.hidden;};
    choice.onchange();name.setCustomValidity('');dialog.showModal();
    (name.hidden?choice:name).focus();
  }
  function addPath(p){const a=p.split('/');for(let i=1;i<=a.length;i++)paths.add(a.slice(0,i).join('/'))}
  name.oninput=()=>name.setCustomValidity('');
  $('#folderForm').onsubmit=e=>{
    e.preventDefault();
    const p=name.hidden?choice.value.slice(1):name.value.split('/').map(s=>s.trim()).join('/');
    if(!name.hidden&&(p.split('/').some(x=>!x)||p.split('/').length>6||p!==editing&&paths.has(p))){
      name.setCustomValidity('名称为空、已存在或超过六层');name.reportValidity();return;
    }
    if(editing&&p!==editing){
      const moved=sorted().filter(x=>matches(x,editing));
      if(matches(p,editing)){name.setCustomValidity('无法移入自身');name.reportValidity();return;}
      for(const x of moved){paths.delete(x);addPath(p+x.slice(editing.length));}
      for(const [id,x] of members)if(matches(x,editing))members.set(id,p+x.slice(editing.length));
    }
    if(p)addPath(p);
    if(book){if(p)members.set(book.id,p);else members.delete(book.id);}
    commit(book?mode:'/'+p);
  };
  $('#folderDialog .dlgTitle button').onclick=()=>dialog.close();
  $('#deleteFolder').onclick=()=>{
    if(!editing||!confirm('删除此分类和下级分类？书籍仍保留在本地。'))return;
    for(const x of paths)if(matches(x,editing))paths.delete(x);
    for(const [id,x] of members)if(matches(x,editing))members.delete(id);
    commit('local');
  };
  $('#editFolder').onclick=()=>show(null,path());
  for(const btn of bar.querySelectorAll('[data-folder]'))btn.onclick=()=>select(btn.dataset.folder);
  filter.onchange=()=>filter.value==='new'?show():select(filter.value);
  dialog.onclose=()=>{filter.value=mode==='stars'?'local':mode;};
  return {
    local:()=>select('local'),
    showStars:()=>mode==='stars',
    emptyText:()=>mode==='stars'?'还没有收藏':path()?'此文件夹暂无图书':'还没有书，可以导入或订阅。',
    sync(local,count){
      bar.hidden=!local;if(!local)return;
      if(path()&&!paths.has(path()))mode='local';
      for(const b of bar.querySelectorAll('[data-folder]'))b.setAttribute('aria-pressed',String(mode===b.dataset.folder));
      bar.querySelector('[data-folder=stars]').textContent='收藏夹'+(count?' '+count:'');
      filter.replaceChildren(new Option('分类','local'),new Option('按作者','author'),new Option('按原文语言','language'),...options(),new Option('新建文件夹…','new'));
      filter.value=mode==='stars'?'local':mode;
      $('#editFolder').textContent=path()?'编辑文件夹':'新建文件夹';
      $('#expandGroups').hidden=!grouped();
    },
    filter:items=>path()?items.filter(b=>matches(members.get(b.id),path())):items,
    assignButton(b){
      const btn=el('button',members.get(b.id)?.split('/').at(-1)||'归类','file-book');
      btn.type='button';btn.title=members.get(b.id)||'移入文件夹';btn.setAttribute('aria-label',b.title+' · 归类');
      btn.onclick=()=>show(b);return btn;
    },
    group(grid,books){
      if(!grouped())return;
      const groups=new Map(),cards=[...grid.children],toggle=$('#expandGroups');
      books.forEach((b,i)=>{
        const key=mode==='author'?b.author||'未知作者':b.source_language?BookLanguages.full(b.source_language):'未标语言';
        if(!groups.has(key))groups.set(key,[]);groups.get(key).push(cards[i]);
      });
      const sections=[];
      const label=()=>{toggle.textContent=sections.every(d=>d.open)?'全部收起':'全部展开'};
      for(const [key,items] of [...groups].sort(([a],[b])=>a.localeCompare(b,'zh'))){
        const section=el('details',null,'book-group'),body=el('div',null,'books'),id=mode+':'+key;
        body.append(...items);section.append(el('summary',key+' · '+items.length+' 本'),body);
        section.open=open.has(id)||!!$('#search').value;
        section.ontoggle=()=>{if(!section.isConnected)return;if(section.open)open.add(id);else open.delete(id);label()};
        sections.push(section);
      }
      grid.replaceChildren(...sections);toggle.hidden=!sections.length;label();
      toggle.onclick=()=>{const next=!sections.every(d=>d.open);for(const d of sections)d.open=next;label()};
    }
  };
}
const folders=createShelfFolders();
function privateShelf(){
  // The default view counts only books on this device. Stars are metadata.
  const books=new Map();
  for(const book of library){
    if(isOwned(book)&&(!books.has(book.id)||book.local))books.set(book.id,book);
  }
  if(!folders.showStars())return [...books.values()];
  const available=new Map(library.filter(b=>!b.local).map(b=>[b.id,b]));
  return Object.values(favorites).filter(b=>typeof b?.id==='string'&&typeof b.title==='string')
    .map(b=>books.get(b.id)||(!b.wasLocal&&available.get(b.id))||{...b,unavailable:true,bookmark:b.wasLocal===false,cover:false});
}
// Keep the opened card at its former height even after a change of column count.
let shelfAnchor=null;
function shelfCard(id){
  return $('#grid .card[data-book-id="'+CSS.escape(id)+'"]');
}
function restoreShelfAnchor(){
  if(!shelfAnchor||$('#shelf').hidden||$('#publicCatalog[aria-busy="true"]'))return;
  const {id,top,from}=shelfAnchor;
  const card=shelfCard(id);
  if(!card&&searchController)return;
  shelfAnchor=null;
  if(card&&shelf===from){
    scrollBy(0,card.getBoundingClientRect().top-top);
    card.querySelector('a.book-link')?.focus({preventScroll:true});
  }
}
function drawShelf(){
  const focused=document.activeElement.closest('#grid .card')?.dataset.bookId;
  const contentOption=$('#searchField option[value=content]');
  contentOption.hidden=contentOption.disabled=!canSearchContent();
  const selected=searchScope(),query=normalizeTerm($('#search').value),contentQuery=selected==='content'&&!!query;
  const catalogView=shelf==='catalog'&&!browserMode&&!contentQuery;
  $('#shelves').hidden=false;
  for(const btn of $('#shelves').children){
    btn.hidden=ipcLab&&!nativeCatalogEnabled&&btn.dataset.shelf==='catalog';btn.setAttribute('aria-pressed',String(btn.dataset.shelf===shelf));
  }
  $('#shelfName').textContent=shelf==='local'?'私人书架':'公共书架';
  $('#sourcesButton').hidden=ipcLab&&!nativeCatalogEnabled;
  $('#sourcesButton').textContent=shelf==='local'?'导入与订阅':'添加订阅';
  $('#sourceBrowse').hidden=!catalogView;
  $('#publicSourcePicker').hidden=shelf!=='catalog'||!browserMode||$('#publicSourcePicker').options.length<2;
  const sourceAvailability=$('#sourceAvailability');
  if(sourceAvailability){
    const privateNotice=shelf==='local'&&hasSiteShelf(serverState)&&sharedPrivateStatus;
    sourceAvailability.hidden=!(privateNotice||shelf==='catalog'&&usingSiteFallback);
    sourceAvailability.textContent=privateNotice?(sharedPrivateStatus==='loading'?'正在读取本机私人书库…':sharedPrivateStatus==='partial'?'已关联目录暂不可读；仍显示可访问的本机缓存。':'本机私人书库暂不可用，请重试或重新授权。本站书库仍可阅读。'):
      sharedProbe?.error?'订阅源暂不可用，当前显示本站书库。':'正在检查所选订阅源，当前显示本站书库。';
  }
  $('.search-semantic').hidden=!canSearchSemantic();
  $('#grid').hidden=catalogView;$('#publicCatalog').hidden=!catalogView;
  previewObserver.disconnect();
  if(catalogView){
    $('#empty').hidden=true;window.showLibraryCatalog();
    // Existing server publications and administrator review stay in the same public shelf.
    if(!library.some(b=>!b.local)){$('#grid').replaceChildren();return;}
    $('#grid').hidden=false;
  }else window.hideLibraryCatalog();
  folders.sync(shelf==='local',Object.keys(favorites).length);
  const available=shelf==='local'?folders.filter(privateShelf()):library.filter(book=>!book.local&&!book.offlineSaved);
  const language=catalogView?$('#searchLanguage').value:syncLanguageFilter(available);
  const books=available.filter(book=>BookLanguages.matches(book,language));
  const grid=$('#grid');
  grid.replaceChildren();
  const results=contentQuery?[]:query?books.filter(shelfMatcher(query,selected))
    .sort((a,b)=>bookRank(a,query)-bookRank(b,query)):books;
  if(searchIds.length&&(contentQuery||query&&shelf==='catalog')){
    const visible=new Map(books.filter(b=>!b.browser&&(contentQuery||b.public)).map(b=>[b.id,b]));
    const included=new Set(results.map(book=>book.id));
    for(const id of searchIds){
      const book=visible.get(id);
      if(book&&!included.has(id)){results.push(book);included.add(id);}
    }
  }
  const localBooks=new Map(library.filter(b=>b.local).map(b=>[b.id,b]));
  for(const b of results){
    const card=bookCard(b);
    const hit=contentQuery&&contentHits.get(b.id);
    if(hit)card.querySelector('.book-link').href=url(b.id,encodeURIComponent(hit.chapter_id),bookOrigin(b))+(hit.block_id?'/'+encodeURIComponent(hit.block_id):'');
    const controls=el('div',null,'favorite-controls');
    controls.append(favoriteButton(b));
    if(b.library_source)controls.append(el('small',b.library_source));
    if(shelf==='local'&&isOwned(b))controls.append(folders.assignButton(b));
    if(b.bookmark)controls.append(el('small','未下载'));
    else if(b.unavailable)controls.append(el('small','副本暂不可用'));
    else if(shelf==='local'&&!isOwned(b))controls.append(el('small','仅收藏 · 未下载'));
    card.append(controls);
    if(shelf==='local'&&b.bookmark){
      const btn=el('button','查看来源','offline-book');btn.type='button';
      btn.onclick=()=>{
        selectShelf('catalog');
        const source=/^[a-f0-9]{64}$/.test(b.remote||'')?b.remote:null;
        rememberPref(sourcePrefKey,source||'auto');
        location.assign(source?sharedShelfUrl(source):'/');
      };
      card.append(btn);
    }else if(shelf==='local'&&b.unavailable){
      // A favorite can survive a revoked directory or withdrawn source. Its
      // stored identity alone cannot prove where a new copy should be read.
      const btn=el('button','找回副本','offline-book');btn.type='button';
      btn.setAttribute('aria-label',b.title+' · 找回副本');
      btn.title='重新关联原书库，或从可信来源获取';
      btn.onclick=()=>$('#sourcesButton').click();card.append(btn);
    }else if(b.browser&&!b.local){
      const existing=shelf==='catalog'&&localBooks.has(b.id);
      const btn=el('button',existing?'阅读':'获取','offline-book');btn.type='button';btn.setAttribute('aria-label',b.title+' · '+btn.textContent);
      btn.onclick=async()=>{
        if(existing){selectShelf('local');location.hash=url(b.id,pref('obl.chapter.'+b.id)||b.start,'private');return;}
        btn.disabled=true;
        try{
          if(shelf==='local'){
            const store=await browserApi(),destination=await store?.directoryStatus();
            if(destination?.permission!=='granted'){
              $('#sourcesButton').click();
              $('#copiesStatus').textContent='请先选择并授权本机书库，再获取书籍';
              return;
            }
          }
          const saved=await (await readerApi()).save(b.id);
          OpenBookOffline.send('shell').catch(()=>{});await route();
          message(saved.directoryWarning||'已保存到私人书架');
        }catch(e){message(e.message)}finally{btn.disabled=false}
      };card.append(btn);
    }else if(b.browser&&b.local&&b.storage!=='folder'&&shelf==='local'){
      const btn=el('button','移除副本');btn.onclick=async()=>{if(confirm('移除此书的本地副本？')){await (await browserApi()).removeBook(b.id);localReader=null;await route()}};card.append(btn);
    }else if(!publicRead&&!b.browser&&!serverState.direct_view&&!serverState.shared_library&&!b.local&&!b.unavailable&&b.public===true&&OpenBookOffline.available){
      // Mixed shelves may contain direct Git titles and ordinary published
      // site titles together. Only the latter have a Rust offline manifest.
      const controls=el('div',null,'offline-controls');
      const saved=b.offlineSaved||savedBooks.has(b.id), pending=offlinePending.has(b.id);
      const toFolder=folderConfigured&&!shelfOffline&&!b.offlineSaved&&!saved;
      const copy=toFolder&&localBooks.get(b.id)?.storage==='folder'&&localBooks.get(b.id);
      const btn=el('button',pending?'保存中…':copy?'阅读':toFolder?'存到书库':saved?'移除离线副本':'保存离线','offline-book');
      if(toFolder&&!copy)btn.title='原文与本站默认译本 · '+b.edition;
      btn.type='button';btn.disabled=pending||(shelfOffline&&!saved)||sharedPrivateStatus==='loading';
      btn.setAttribute('aria-label',b.title+' · '+btn.textContent);
      btn.onclick=async()=>{
        if(copy){selectShelf('local');location.hash=url(copy.id,pref('obl.chapter.'+copy.id)||copy.start,'private');return;}
        offlinePending.add(b.id);
        drawShelf();
        try{
          if(toFolder){
            const store=await browserApi(),destination=store?.captureDestination();
            if(!destination?.handle||(await store.directoryStatus()).permission!=='granted')
              throw Error('请在私人书架重新授权书库文件夹');
            const item=await OpenBookOffline.send('folder',{id:b.id});
            if((await store.books()).some(book=>book.id===b.id))throw Error('书库已有这本书');
            await store.saveBook({...item,destination});
            localReader=null;
            await route();
            message('已存到「'+destination.handle.name+'」');
            return;
          }
          const result=await OpenBookOffline.send(saved?'remove':'save',{id:b.id});
          if(result.saved)savedBooks.add(b.id);else savedBooks.delete(b.id);
          if(saved&&b.offlineSaved&&!result.saved)await route();
          message(saved?'已移除离线副本':result.saved?'已保存，可以离线阅读':'此书已不可下载');
        }catch(e){message(e.message)}
        finally{offlinePending.delete(b.id);drawShelf()}
      };
      controls.append(btn);
      if(saved)controls.append(el('small','已离线保存'));
      card.append(controls);
    }
    if(admin&&!b.browser&&!serverState.direct_view&&!b.local&&!b.unavailable&&shelf==='catalog'){
      const btn=el('button',b.public?'下架':'上架','publish'+(b.public?'':' draft'));
      btn.onclick=async()=>{
        if(!confirm((b.public?'下架':'向所有访客开放')+'《'+b.title+'》的原文和 '+b.edition+' 译文？'))return;
        try{await api('book/'+b.id,'PUT',{public:!b.public});await route()}catch(e){message(e.message)}
      };
      card.append(btn);
    }
    grid.append(card);
  }
  if(shelf==='local')folders.group(grid,results);
  if(!catalogView)$('#amount').textContent=results.length+' 本';
  $('#empty').textContent=(contentQuery&&contentStatus)||((query||language)?'没有符合条件的图书':
    shelf==='local'?folders.emptyText():remoteError?(chosenSource?'所选订阅源暂不可用，可在「更多」切换。':'公共目录暂不可用，可继续使用私人书架。'):'暂无图书');
  $('#empty').hidden=catalogView||!!results.length;
  if(focused)shelfCard(focused)?.querySelector('a.book-link')?.focus({preventScroll:true});
  restoreShelfAnchor();
}

async function route(){
  const current=++ticket, requestedHash=location.hash;
  const {kind,id,cid,jump,origin}=readRoute(requestedHash);
  const initialShelf=!shelfInitialized;
  if(initialShelf){
    shelf=ipcLab||pref('obl.shelf')==='local'?'local':'catalog';
    shelfInitialized=true;
  }
  const displayedBook=kind==='read'&&visibleBook(id,origin);
  const reuseShelf=requestedHash!==renderedHash&&displayedBook&&!displayedBook.unavailable
    &&(!displayedBook.browser||displayedBook.local||remoteReader);
  const privateOnly=kind==='read'?(origin==='private'||!origin&&(displayedBook?bookOrigin(displayedBook)==='private':shelf==='local')):shelf==='local';
  let redirecting=false;
  if(renderedHash!==null&&requestedHash!==renderedHash&&!$('#reader').hidden)Reader.setTransition(true);
  try{
    // Opening a displayed book or changing chapters needs no new shelf scan.
    const state=reuseShelf?{...serverState,books:library,admin,offline:shelfOffline,direct_view:directView}:await getState(privateOnly);
    if(current!==ticket)return;
    if(ipcLab){
      if(!nativeCatalogEnabled)shelf='local';
      else if(initialShelf&&kind!=='read')shelf=pref('obl.shelf')||(state.books.some(b=>b.local)?'local':'catalog');
    }
    admin=!!state.admin;library=state.books;
    try{favorites=JSON.parse(pref('obl.favorites')||'{}')||{}}catch{}shelfOffline=state.offline===true;
    directView=state.direct_view===true;
    libraryDownloadEnabled=state.library_downloads===true;
    if(state.shared_live){
      await hydrateSharedSite(current,requestedHash,kind,id,origin);
      if(current!==ticket)return;
    }
    $('#account').hidden=ipcLab||shelfOffline||publicRead||serverState.shared_library===true;
    $('#reviewButton').hidden=ipcLab||publicRead||shelfOffline||serverState.review_available!==true;

    if(publicRead){$('#semanticSearch').disabled=true;$('#semanticSearch').closest('label').hidden=true;}
    if(!reuseShelf&&!publicRead&&OpenBookOffline.available&&(!serverState.direct_view||navigator.serviceWorker.controller)){
      // A changed deployment must not offer a previous site’s cached shelf as direct books.
      const ids=serverState.direct_view?[]:serverState.books.filter(book=>!book.local&&book.public===true).map(book=>book.id);
      OpenBookOffline.send(shelfOffline?'list':'reconcile',{ids}).then(found=>{
        if(current!==ticket)return;
        if(found.length===savedBooks.size&&found.every(id=>savedBooks.has(id)))return;
        savedBooks=new Set(found);
        if(!$('#shelf').hidden)drawShelf();
      }).catch(()=>{});
    }
    $('#account').textContent=admin?($('#reviewButton').hidden?'退出管理':'管理后台'):'登录';
    if(requestedHash==='#login'){
      history.replaceState(null,'','#/');
      if(admin&&state.review_available){location.replace('/web/admin.html');return}
      if(!admin&&!$('#account').hidden){loginForAdmin=true;$('#account').click();}
    }
    const active=kind==='read'&&visibleBook(id,origin);
    if(active&&(active.id!==id||!origin)){
      history.replaceState(null,'',url(active.id,cid,bookOrigin(active))+(jump?'/'+jump:''));return route();
    }
    if(!active||active.unavailable){
      if(!await Reader.hide())return;
      if(kind==='read'){
        history.replaceState(null,'','#/');
        if(origin)message(origin==='public'?'所选公共来源暂不可用；私人副本仍可单独阅读。':'所选私人副本暂不可用，请在私人书架核对。');
      }
      renderedHash=location.hash;
      $('#shelf').hidden=false;document.title='OpenBook Project';searchShelf();notifyAiState();return;
    }
    if(!$('#shelf').hidden){
      const card=shelfCard(id);
      shelfAnchor=card?{id,top:card.getBoundingClientRect().top,from:shelf}:null;
    }
    window.hideLibraryCatalog?.();
    if(active.offlineSaved)shelf='local';
    else if(shelf!=='local'||(!active.local&&!isFavorite(id)&&!savedBooks.has(id)))shelf=active.local?'local':'catalog';
    directView=!active.offlineSaved&&!!(active.browser||serverState.direct_view);
    const request=requestForBook(active);
    const canChoose=!!(active.local||directView||(!active.offlineSaved&&!shelfOffline&&active.editions?.length>1));
    const next=await request('book/'+id+(canChoose?'?edition='+encodeURIComponent(editionOf(active)):''));
    next.readOrigin=bookOrigin(active);next.readRequest=request;next.canChoose=canChoose;
    if(current!==ticket)return;
    if(!next.toc.some(c=>c.id===cid)){redirecting=true;location.replace(url(id,next.start,bookOrigin(active)));return}
    if(!await Reader.show(next,cid,jump&&decodeURIComponent(jump),()=>current===ticket&&requestedHash===location.hash))return;
    if(current!==ticket||requestedHash!==location.hash)return;
    renderedHash=requestedHash;
    rememberPref('obl.chapter.'+id,cid);
    if(!directView&&!shelfOffline&&OpenBookOffline.available&&!active.local&&active.public===true&&!(Date.now()-(offlineRefreshing.get(id)||0)<600000)){
      offlineRefreshing.set(id,Date.now());
      OpenBookOffline.send('refresh',{id}).then(result=>{
        if(result.saved)savedBooks.add(id);else savedBooks.delete(id);
      }).catch(()=>offlineRefreshing.delete(id));
    }
    document.title=next.title+' · OpenBook Project';
    $('#notice').hidden=true;
    notifyAiState();
  }catch(e){
    if(current===ticket){
      message(e.message);
      if(publicRead&&!library.length){
        $('#account').hidden=true;
        $('#shelfName').textContent='公共书架';
        $('#empty').hidden=false;$('#empty').textContent='目录暂不可用，请重试或切换来源。';
        const retry=el('button','重试');retry.onclick=()=>route();$('#empty').append(retry);
      }
    }
  }
  finally{
    if(current===ticket&&!redirecting){
      if(renderedHash!==null&&requestedHash===location.hash&&renderedHash!==requestedHash&&!$('#reader').hidden){
        history.replaceState(null,'',renderedHash);
      }
      Reader.setTransition(false);
    }
  }
}
$('#account').onclick=async()=>{
  if(admin&&!$('#reviewButton').hidden){location.assign('/web/admin.html');return}
  if(admin){await api('logout','POST');location.href='/';return}
  $('#login .error').textContent='';$('#login').showModal();$('#password').focus();
};
$('#login').addEventListener('close',()=>{loginForAdmin=false;$('#password').value='';$('#rememberDevice').checked=false});
$('#loginForm').onsubmit=async e=>{
  e.preventDefault();$('#loginForm .ok').disabled=true;
  try{
    await api('login','POST',{password:$('#password').value,remember:$('#rememberDevice').checked});
    const enter=loginForAdmin;
    $('#login').close();
    if(enter)location.replace('/web/admin.html');else await route();
  }
  catch(err){$('#login .error').textContent=err.message}finally{$('#loginForm .ok').disabled=false}
};

$('#shelves').onclick=e=>{
  if(!e.target.dataset.shelf)return;
  if(shelf===e.target.dataset.shelf)return;
  selectShelf(e.target.dataset.shelf);$('#search').value='';resetShelfFilters();
  if(shelf==='catalog'&&publicDeferred)route();else searchShelf();
};
const shelfView=$('#shelfView');
shelfView.value=pref('obl.shelfView')==='list'?'list':'cover';
$('#shelf').dataset.view=shelfView.value;
shelfView.onchange=()=>{
  $('#shelf').dataset.view=shelfView.value;
  rememberPref('obl.shelfView',shelfView.value);
};
$('#search').oninput=searchShelf;
$('#clearFilters').onclick=()=>{resetShelfFilters();searchShelf();$('#search').focus();};
$('#searchField').onchange=$('#searchLanguage').onchange=$('#semanticSearch').onchange=searchShelf;
const advancedSearch=$('#advancedSearch');
const shelfTools=advancedSearch.querySelector('.search-options');
const shelfToolsAnchor=$('.shelf-search');
function placeShelfTools(){
  if(!advancedSearch.open||$('#shelf').hidden)return;
  const rect=shelfToolsAnchor.getBoundingClientRect();
  const viewport=window.visualViewport;
  const top=Math.max(viewport?.offsetTop||0,$('#shelfBar').getBoundingClientRect().bottom);
  const bottom=(viewport?.offsetTop||0)+(viewport?.height||window.innerHeight);
  const above=Math.max(0,rect.top-top-12);
  const below=Math.max(0,bottom-rect.bottom-12);
  const fullHeight=shelfTools.scrollHeight+2;
  const useAbove=above>=fullHeight||above>below;
  advancedSearch.dataset.placement=useAbove?'above':'below';
  shelfTools.style.setProperty('--shelf-tools-space',Math.floor(useAbove?above:below)+'px');
}
advancedSearch.open=pref('obl.shelfAdvanced')==='1';
// The native toggle event can be coalesced past an immediate reload.
// Persist the reflected state as soon as the attribute changes.
new MutationObserver(()=>{
  rememberPref('obl.shelfAdvanced',advancedSearch.open?'1':'0');
  placeShelfTools();
}).observe(advancedSearch,{attributeFilter:['open']});
new ResizeObserver(placeShelfTools).observe(shelfTools);
window.addEventListener('resize',placeShelfTools);
window.addEventListener('scroll',placeShelfTools,{passive:true});
window.visualViewport?.addEventListener('resize',placeShelfTools);
document.addEventListener('pointerdown',event=>{
  if(advancedSearch.open&&!$('#shelf').hidden&&!shelfToolsAnchor.contains(event.target)&&!event.target.closest('dialog,#shelfBar')){
    advancedSearch.open=false;
  }
});
document.addEventListener('keydown',event=>{
  if($('#shelf').hidden||document.querySelector('dialog[open]'))return;
  if(event.key==='Escape'&&advancedSearch.open){
    advancedSearch.open=false;
    advancedSearch.querySelector('summary').focus();
    event.preventDefault();
  }
});
$('#einkToggleReader')?.addEventListener('click',toggleEinkMode);
$('#einkScrollToggle')?.addEventListener('click',toggleEinkPagination);
window.addEventListener('pageshow',event=>{if(event.persisted)route()});
// Retry a remembered subscription on connectivity changes, never while reading.
function refreshSubscription(){
  if(!chosenSource||!hasSiteShelf(serverState))return;
  sharedProbe=null;
  if(shelf==='catalog'&&!$('#shelf').hidden)route();
}
window.addEventListener('online',refreshSubscription);
window.addEventListener('offline',refreshSubscription);
window.onhashchange=()=>{document.querySelectorAll('dialog[open]').forEach(d=>d.close());route()};

applyEinkMode();
window.addEventListener('DOMContentLoaded',()=>route(),{once:true});

$('#reviewButton').onclick=()=>openReviewDesk();
async function openReviewDesk(current,contribution){
  if(!serverState.review_available||publicRead||shelfOffline||current&&!admin)return;
  if(current){
    location.assign('/web/admin.html?'+new URLSearchParams({view:'proof',...current}));
    return;
  }
  const route=location.hash;
  $('#advancedSearch').open=false;
  try{
    const {openReview}=await import('/web/review.js?v=8');
    if(location.hash!==route||!serverState.review_available||current&&!admin)return;
    openReview({contribution,books:serverState.books.filter(b=>b.public&&!b.local),serverApi});
  }catch{ message('审核工作台暂不可用') }
};
