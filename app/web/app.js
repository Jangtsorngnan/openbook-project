'use strict';
const $=s=>document.querySelector(s);
function el(tag,text,cls){
  const node=document.createElement(tag);
  if(text!=null)node.textContent=text;
  if(cls)node.className=cls;
  return node;
}
let admin=false, library=[],ticket=0,timer,shelfOffline=false,renderedHash=null;
let savedBooks=new Set();
const offlineRefreshing=new Map();
const offlinePending=new Set();
function pref(key){try{return localStorage.getItem(key)}catch{return null}}
function rememberPref(key,value){try{localStorage.setItem(key,value)}catch{}}
let einkMode=pref('obl.eink')==='1';
let einkPaginate=pref('obl.einkPaginate')!=='0';
function applyEinkMode(){
  document.documentElement.classList.toggle('eink-mode',einkMode);
  document.documentElement.classList.toggle('eink-paginated',einkMode&&einkPaginate);
  for(const id of ['#einkToggleShelf','#einkToggleReader']){
    const btn=$(id);
    if(!btn)continue;
    btn.setAttribute('aria-pressed',String(einkMode));
    btn.textContent=einkMode?'墨水屏 · 开':'墨水屏';
  }
  if(typeof Reader!=='undefined'&&typeof Reader.syncEink==='function'){
    Reader.syncEink(einkMode,einkPaginate);
  }
}
function toggleEinkMode(){
  einkMode=!einkMode;
  rememberPref('obl.eink',einkMode?'1':'0');
  applyEinkMode();
  message(einkMode?'已开启软件墨水屏模式':'已退出软件墨水屏模式');
}
function toggleEinkPagination(){
  einkPaginate=!einkPaginate;
  rememberPref('obl.einkPaginate',einkPaginate?'1':'0');
  applyEinkMode();
}

const url=(b,c)=>'#/read/'+b+'/'+c;
function message(text){
  $('#notice').textContent=text;$('#notice').hidden=false;
  clearTimeout(timer);timer=setTimeout(()=>$('#notice').hidden=true,2900);
}
async function api(path,method='GET',data){
  const resp=await fetch('/api/'+path,{method,headers:{'Content-Type':'application/json','X-OBL':'1'},body:data?JSON.stringify(data):undefined,cache:'no-store'});
  const result=await resp.json().catch(()=>({}));
  if(!resp.ok)throw Error(typeof result.detail==='string'?result.detail:'请求失败，请刷新重试');
  return result;
}
function art(index){
  const ns='http://www.w3.org/2000/svg',svg=document.createElementNS(ns,'svg');
  svg.setAttribute('viewBox','0 0 240 180');svg.setAttribute('fill','none');
  svg.setAttribute('stroke','#f3e2ba');svg.setAttribute('stroke-width','.85');
  for(let i=0;i<18;i++){
    const p=document.createElementNS(ns,'path'),r=70-i*3.2;
    const shapes=[
      'M'+(126+i*2-r)+' 89a'+r+' '+r+' 0 1 0 '+(r*2)+' 0a'+r+' '+r+' 0 1 0 '+(-r*2)+' 0',
      'M-10 '+(65+i*5)+' Q95 '+(-25+i*3)+' 125 '+(94+i*2)+' T260 '+(32+i*7),
      'M'+(45+i*3)+' '+(145-i*5)+' L'+(128+i*2)+' '+(15+i*3)+' L'+(212-i*4)+' '+(145-i*2)+' Z',
      'M'+(54+i*5)+' 158V88 Q'+(54+i*5)+' '+(23+i*2)+' 124 '+(23+i*2)+' T'+(194-i*2)+' 88V158'
    ];
    p.setAttribute('d',shapes[index%4]);svg.append(p);
  }
  return svg;
}
let shelf='local';
function editionOf(book){
  const saved=pref('obl.edition.'+book.id);
  return book.local&&book.editions?.includes(saved)?saved:book.edition;
}
const normalizeTerm=value=>String(value??'').normalize('NFKC').toLowerCase().trim();
const privateKey=book=>'obl.privateTags.'+JSON.stringify([!!book.local,book.id]);
function privateTags(book){
  try{
    const tags=JSON.parse(pref(privateKey(book))||'[]');
    return Array.isArray(tags)?tags.filter(tag=>typeof tag==='string').slice(0,12):[];
  }catch{return []}
}
function meetsQuery(book,query,subject,mine,author,source){
  const tags=book.public_tags||[];
  if(subject&&!tags.some(tag=>normalizeTerm(tag)===subject))return false;
  if(author&&normalizeTerm(book.author)!==author)return false;
  if(source&&normalizeTerm(book.public_source)!==source)return false;
  const fields=[book.title,book.author,book.public_source,...tags,...mine].map(normalizeTerm);
  return normalizeTerm(query).split(/\s+/).every(word=>fields.some(field=>field.includes(word)));
}
function showOptions(books,id,all,values){
  const select=$(id),entries=new Map();
  for(const book of books)for(const tag of values(book)){
    const key=normalizeTerm(tag);
    if(key&&!entries.has(key))entries.set(key,tag);
  }
  const next=[...entries].sort((a,b)=>a[1].localeCompare(b[1],'zh'));
  const signature=JSON.stringify(next);
  if(select.dataset.options!==signature){
    const selected=select.value;
    select.replaceChildren(new Option(all,''),...next.map(([key,label])=>new Option(label,key)));
    if(entries.has(selected))select.value=selected;
    select.dataset.options=signature;
  }
  return !!next.length;
}
function tagControls(card,book,mine){
  const tags=book.public_tags||[];
  if(tags.length){
    const list=el('ul',null,'subject-tags');
    list.setAttribute('aria-label','公开主题');
    for(const tag of tags)list.append(el('li',tag));
    card.append(list);
  }
  if(book.public_source)card.append(el('small','来源：'+book.public_source,'book-origin'));
  const disclosure=el('details',null,'personal-tags');
  const summary=el('summary',mine.length?'私人标签：'+mine.join('、'):'私人标签');
  const form=el('form'),label=el('label','仅保存在此浏览器，用逗号分隔');
  const input=el('input'),save=el('button','保存');
  input.maxLength=400;input.value=mine.join('，');label.append(input);
  save.type='submit';form.append(label,save);disclosure.append(summary,form);
  form.onsubmit=e=>{
    e.preventDefault();
    const seen=new Set(),next=[];
    for(const raw of input.value.split(/[,，、]/)){
      const tag=raw.trim().slice(0,40),key=normalizeTerm(tag);
      if(!key||seen.has(key))continue;
      seen.add(key);next.push(tag);
      if(next.length===12)break;
    }
    try{if(next.length)localStorage.setItem(privateKey(book),JSON.stringify(next));else localStorage.removeItem(privateKey(book))}
    catch{message('此浏览器无法保存私人标签');return}
    drawShelf();document.getElementById(summary.id)?.focus();message('私人标签已保存');
  };
  summary.id='private-tags-'+book.id;
  card.append(disclosure);
}
function drawShelf(){
  const hasLocal=library.some(b=>b.local),hasSite=library.some(b=>!b.local);
  if(!hasLocal)shelf='site';else if(!hasSite)shelf='local';
  $('#shelves').hidden=!(hasLocal&&hasSite);
  for(const btn of $('#shelves').children)btn.setAttribute('aria-pressed',String(btn.dataset.shelf===shelf));
  const books=library.filter(book=>!!book.local===(shelf==='local'));
  $('#subject-filter').hidden=!showOptions(books,'#subject','全部主题',b=>b.public_tags||[]);
  const authors=showOptions(books,'#author','全部作者',b=>[b.author]);
  const sources=showOptions(books,'#source','全部来源',b=>[b.public_source]);
  $('#extra-filters').hidden=!authors&&!sources;
  $('#author').disabled=!authors;$('#source').disabled=!sources;
  const query=$('#search').value,subject=$('#subject').value,author=$('#author').value,source=$('#source').value,grid=$('#grid');
  grid.replaceChildren();
  for(const b of books){
    const mine=privateTags(b);
    if(!meetsQuery(b,query,subject,mine,author,source))continue;
    const card=el('section',null,'card'),a=el('a'),cover=el('div',null,'cover cloth'+b.color);
    a.href=url(b.id,pref('obl.chapter.'+b.id)||b.start);
    const fallback=()=>{
      const title=el('strong',b.title);
      const length=[...b.title].reduce((n,c)=>n+(/[^\x00-\xff]/.test(c)?1:.56),0);
      if(length>11)title.className=length>17?'long':'medium';
      cover.replaceChildren(title,art(b.color),el('small',b.author));
    };
    if(b.cover){
      const img=el('img');img.alt=b.title;img.loading='lazy';
      img.onerror=fallback;img.src='/api/book/'+b.id+'/cover';cover.append(img);
    }else fallback();
    const meta=el('div',null,'meta');
    meta.append(el('span',b.author),el('span',b.count+' 章'));
    if(b.local&&b.editions.length>1){
      const select=el('select');
      select.setAttribute('aria-label',b.title+' · 译本');
      for(const name of b.editions)select.add(new Option(name,name));
      select.value=editionOf(b);
      select.onchange=()=>rememberPref('obl.edition.'+b.id,select.value);
      meta.append(select);
    }else meta.append(el('span',b.edition));
    a.append(cover,el('h3',b.title));card.append(a,meta);
    tagControls(card,b,mine);
    if(!b.local&&b.public===true&&window.isSecureContext&&OpenBookOffline.available){
      const controls=el('div',null,'offline-controls');
      const saved=savedBooks.has(b.id), pending=offlinePending.has(b.id);
      const btn=el('button',pending?'保存中…':saved?'移除离线副本':'保存离线','offline-book');
      btn.type='button';btn.disabled=pending||(shelfOffline&&!saved);
      btn.setAttribute('aria-label',b.title+' · '+btn.textContent);
      btn.onclick=async()=>{
        offlinePending.add(b.id);
        drawShelf();
        try{
          const result=await OpenBookOffline.send(saved?'remove':'save',{id:b.id});
          if(result.saved)savedBooks.add(b.id);else savedBooks.delete(b.id);
          message(saved?'已移除离线副本':result.saved?'已保存，可以离线阅读':'此书已不可下载');
        }catch(e){message(e.message)}
        finally{offlinePending.delete(b.id);drawShelf()}
      };
      controls.append(btn);
      if(saved)controls.append(el('small','已离线保存'));
      card.append(controls);
    }
    if(admin&&!b.local){
      const btn=el('button',b.public?'下架':'上架','publish'+(b.public?'':' draft'));
      btn.onclick=async()=>{
        if(!confirm((b.public?'下架':'向所有访客开放')+'《'+b.title+'》的原文和 '+b.edition+' 译文？'))return;
        try{await api('book/'+b.id,'PUT',{public:!b.public});await route()}catch(e){message(e.message)}
      };
      card.append(btn);
    }
    grid.append(card);
  }
  $('#amount').textContent=grid.childElementCount+' 本';
  $('#empty').textContent=(query.trim()||subject||author||source)?'没有符合条件的图书':'暂无图书';
  $('#empty').hidden=!!grid.childElementCount;
}

async function route(){
  const current=++ticket, requestedHash=location.hash;
  let redirecting=false;
  if(renderedHash!==null&&requestedHash!==renderedHash&&!$('#reader').hidden)Reader.setTransition(true);
  try{
    const state=await api('books');
    if(current!==ticket)return;
    admin=state.admin;library=state.books;shelfOffline=state.offline===true;
    $('#account').hidden=shelfOffline;
    if(OpenBookOffline.available){
      const ids=library.filter(book=>!book.local&&book.public===true).map(book=>book.id);
      OpenBookOffline.send(shelfOffline?'list':'reconcile',{ids}).then(found=>{
        if(current!==ticket)return;
        savedBooks=new Set(found);
        if(!$('#shelf').hidden)drawShelf();
      }).catch(()=>{});
    }
    $('#account').textContent=admin?'退出管理':'管理员登录';
    const [,kind,id,cid,jump]=requestedHash.split('/');
    const active=kind==='read' && library.find(b=>b.id===id);
    if(!active){
      if(!await Reader.hide())return;
      if(kind==='read')history.replaceState(null,'','#/');
      renderedHash=location.hash;
      $('#shelf').hidden=false;document.title='OpenBook Project';drawShelf();scrollTo(0,0);return;
    }
    shelf=active.local?'local':'site';
    const next=await api('book/'+id+(active.local?'?edition='+encodeURIComponent(editionOf(active)):''));
    if(current!==ticket)return;
    if(!next.toc.some(c=>c.id===cid)){redirecting=true;location.replace(url(id,next.start));return}
    if(!await Reader.show(next,cid,jump&&decodeURIComponent(jump),()=>current===ticket&&requestedHash===location.hash))return;
    if(current!==ticket||requestedHash!==location.hash)return;
    renderedHash=requestedHash;
    rememberPref('obl.chapter.'+id,cid);
    if(!shelfOffline&&OpenBookOffline.available&&!active.local&&active.public===true&&!(Date.now()-(offlineRefreshing.get(id)||0)<600000)){
      offlineRefreshing.set(id,Date.now());
      OpenBookOffline.send('refresh',{id}).then(result=>{
        if(result.saved)savedBooks.add(id);else savedBooks.delete(id);
      }).catch(()=>offlineRefreshing.delete(id));
    }
    document.title=next.title+' · OpenBook Project';
    $('#notice').hidden=true;
  }catch(e){if(current===ticket)message(e.message)}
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
  if(admin){await api('logout','POST');location.href='/';return}
  $('#password').value='';$('#login .error').textContent='';$('#login').showModal();$('#password').focus();
};
$('#loginForm').onsubmit=async e=>{
  e.preventDefault();$('#loginForm .ok').disabled=true;
  try{await api('login','POST',{password:$('#password').value});$('#login').close();$('#password').value='';await route()}
  catch(err){$('#login .error').textContent=err.message}finally{$('#loginForm .ok').disabled=false}
};

$('#shelves').onclick=e=>{
  if(!e.target.dataset.shelf)return;
  shelf=e.target.dataset.shelf;$('#search').value='';for(const id of ['#subject','#author','#source'])$(id).value='';drawShelf();
};
$('#search').oninput=drawShelf;
for(const id of ['#subject','#author','#source'])$(id).onchange=drawShelf;
$('#einkToggleShelf')?.addEventListener('click',toggleEinkMode);
$('#einkToggleReader')?.addEventListener('click',toggleEinkMode);
$('#einkScrollToggle')?.addEventListener('click',toggleEinkPagination);
window.onhashchange=()=>{document.querySelectorAll('dialog[open]').forEach(d=>d.close());route()};

applyEinkMode();
route();
