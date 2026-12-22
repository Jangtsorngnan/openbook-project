'use strict';
const $=s=>document.querySelector(s);
function el(tag,text,cls){
  const node=document.createElement(tag);
  if(text!=null)node.textContent=text;
  if(cls)node.className=cls;
  return node;
}

const DEFAULT_TAGS=['历史','哲学','文学','人类学','社会学','数学','密码学','人工智能','金融学','经济学'];
let admin=false, library=[], presetTags=[...DEFAULT_TAGS], ticket=0, timer, shelfOffline=false, renderedHash=null;
let savedBooks=new Set();
const offlineRefreshing=new Map();
const offlinePending=new Set();

let shelf='local';
const selectedTags=new Set();
const FIELD_LABELS={all:'全部',title:'书名',author:'作者',isbn:'ISBN',content:'正文'};
const MATCH_FIELD_CLASS={'书名':'field-title','作者':'field-author','ISBN':'field-isbn','正文':'field-content'};
let searchMode=pref('obl.searchMode')==='exact'?'exact':'semantic';
let exactField='all';
let searchDebounce=null, searchTicket=0, lastSearchState=null, searchPending=false;
let indexStatus=null, statusPollTimer=null, lastIndexedCount=-1;
let uploadStatus=null, activeStage=null, editingTagBook=null;

function pref(key){try{return localStorage.getItem(key)}catch{return null}}
function rememberPref(key,value){try{localStorage.setItem(key,value)}catch{}}

const url=(b,c,jump)=>'#/read/'+b+'/'+c+(jump?'/'+encodeURIComponent(jump):'');

function message(text){
  $('#notice').textContent=text;$('#notice').hidden=false;
  clearTimeout(timer);timer=setTimeout(()=>$('#notice').hidden=true,3200);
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

function editionOf(book){
  const saved=pref('obl.edition.'+book.id);
  return book.local&&book.editions?.includes(saved)?saved:book.edition;
}

function formatScorePct(score){
  const pct=Math.round(Math.max(0,Math.min(1,Number(score)||0))*100);
  return pct+'%';
}

function renderIndexStatusPill(){
  const pill=$('#indexStatusBar');
  if(!pill)return;
  if(!indexStatus||shelfOffline){
    pill.hidden=true;
    return;
  }
  if(indexStatus.indexing){
    pill.hidden=false;
    pill.className='index-pill building';
    pill.textContent='语义向量索引构建中：'+indexStatus.indexed_books+' / '+indexStatus.total_books+' 本（'+indexStatus.model+'）';
  }else if(indexStatus.last_error){
    pill.hidden=false;
    pill.className='index-pill error';
    pill.textContent='向量索引提示：'+indexStatus.last_error;
  }else{
    pill.hidden=true;
  }
}

async function pollSearchStatus(){
  if(shelfOffline)return;
  try{
    const st=await api('search/status');
    const prevCount=lastIndexedCount;
    indexStatus=st;
    lastIndexedCount=st.indexed_books;
    renderIndexStatusPill();
    if(!$('#searchResults').hidden)drawSearchResults();
    if(st.indexing){
      clearTimeout(statusPollTimer);
      statusPollTimer=setTimeout(pollSearchStatus,2500);
    }else{
      clearTimeout(statusPollTimer);
      statusPollTimer=null;
    }
    // Automatically refresh active semantic search when additional books finish indexing.
    const activeQ=$('#search').value.trim();
    if(activeQ&&searchMode==='semantic'&&prevCount>=0&&st.indexed_books>prevCount){
      runSearch(true);
    }
  }catch{}
}

function drawTagBar(shelfBooks){
  const bar=$('#tagBar');
  bar.replaceChildren();
  const counts=new Map();
  for(const t of presetTags)counts.set(t,0);
  for(const b of shelfBooks){
    for(const t of (b.tags||[])){
      if(counts.has(t))counts.set(t,counts.get(t)+1);
    }
  }

  const allBtn=el('button',null,'tag-chip'+(selectedTags.size===0?' active':''));
  allBtn.type='button';
  allBtn.setAttribute('aria-pressed',String(selectedTags.size===0));
  allBtn.append(document.createTextNode('全部'),el('span',String(shelfBooks.length),'chip-count'));
  allBtn.onclick=()=>{selectedTags.clear();onFilterChange()};
  bar.append(allBtn);

  for(const tag of presetTags){
    const count=counts.get(tag)||0;
    const active=selectedTags.has(tag);
    const btn=el('button',null,'tag-chip'+(active?' active':'')+(count===0&&!active?' zero':''));
    btn.type='button';
    btn.dataset.tag=tag;
    btn.setAttribute('aria-pressed',String(active));
    btn.append(document.createTextNode(tag),el('span',String(count),'chip-count'));
    btn.onclick=()=>{
      if(selectedTags.has(tag))selectedTags.delete(tag);else selectedTags.add(tag);
      onFilterChange();
    };
    bar.append(btn);
  }

  if(selectedTags.size>0){
    const clearBtn=el('button','清除筛选','tag-chip clear');
    clearBtn.type='button';
    clearBtn.onclick=()=>{selectedTags.clear();onFilterChange()};
    bar.append(clearBtn);
  }
}

function escapeRegex(s){return s.replace(/[.*+?^${}()|[\]\\]/g,'\\$&')}

function appendHighlightedText(parent, rawText, terms){
  const text=String(rawText||'');
  const cleanTerms=[...new Set((terms||[]).map(t=>String(t||'').trim()).filter(Boolean))].sort((a,b)=>b.length-a.length);
  if(!cleanTerms.length){
    parent.append(document.createTextNode(text));
    return;
  }
  const re=new RegExp(cleanTerms.map(escapeRegex).join('|'),'gi');
  let cursor=0, m;
  while((m=re.exec(text))!==null){
    if(m.index>cursor)parent.append(document.createTextNode(text.slice(cursor,m.index)));
    parent.append(el('mark',m[0]));
    cursor=m.index+m[0].length;
    if(m[0].length===0)break;
  }
  if(cursor<text.length)parent.append(document.createTextNode(text.slice(cursor)));
}

function isCurrentSearchResult(query){
  if(!lastSearchState||lastSearchState.query!==query)return false;
  if((lastSearchState.mode||'semantic')!==searchMode)return false;
  if(searchMode==='exact'&&(lastSearchState.field||'all')!==exactField)return false;
  return true;
}

function syncSearchControls(){
  const modeWrap=$('#searchModes');
  if(modeWrap){
    for(const btn of modeWrap.querySelectorAll('button[data-mode]')){
      btn.setAttribute('aria-pressed',String(btn.dataset.mode===searchMode));
    }
  }
  const input=$('#search');
  if(input){
    input.placeholder=searchMode==='exact'
      ? '精确搜索书名、文本、作者或 ISBN…'
      : '语义搜索（输入问题、概念或主题…）';
  }
  const fieldBar=$('#exactFieldBar');
  if(fieldBar){
    fieldBar.hidden=searchMode!=='exact';
    for(const btn of fieldBar.querySelectorAll('button[data-field]')){
      const active=btn.dataset.field===exactField;
      btn.classList.toggle('active',active);
      btn.setAttribute('aria-pressed',String(active));
    }
  }
}

function drawSearchResults(){
  const panel=$('#searchResults');
  const query=$('#search').value.trim();
  if(!query){
    panel.hidden=true;
    panel.replaceChildren();
    return;
  }

  panel.replaceChildren();
  const head=el('div',null,'sr-head');
  const left=el('div',null,'sr-head-left');
  const right=el('div',null,'sr-head-right');
  const hasCur=isCurrentSearchResult(query);

  if(searchMode==='exact'){
    if(searchPending&&!hasCur){
      left.append(el('span','正在执行精确搜索…','sr-summary'));
    }else if(hasCur){
      const hits=lastSearchState.hits||[];
      const totalBooks=Number(lastSearchState.total_books||0);
      if(totalBooks>0){
        let summary='精确匹配 '+totalBooks+' 本书籍';
        if(hits.length>0){
          summary+=' · 正文命中 '+hits.length+' 处'+(lastSearchState.truncated?'（仅展示前 '+hits.length+' 条）':'');
        }else{
          summary+='（命中书名 / 作者 / ISBN）';
        }
        left.append(el('span',summary,'sr-summary'));
      }else{
        left.append(el('span','未在当前筛选范围精确找到与 “'+query+'” 匹配的结果','sr-summary'));
      }
    }else{
      left.append(el('span','等待精确搜索…','sr-summary'));
    }
    right.append(el('span','精确模式 · '+(FIELD_LABELS[exactField]||exactField),'sr-model-badge'));
  }else{
    const st=(hasCur&&lastSearchState.index_status)||indexStatus;
    if(searchPending&&!hasCur){
      left.append(el('span','正在执行语义向量检索…','sr-summary'));
    }else if(hasCur){
      const hits=lastSearchState.hits||[];
      if(hits.length){
        left.append(el('span','语义向量命中 '+hits.length+' 段 · 覆盖 '+lastSearchState.total_books+' 本相关书籍','sr-summary'));
      }else if(lastSearchState.message){
        left.append(el('span',lastSearchState.message,'sr-summary warn'));
      }else{
        left.append(el('span','未在当前筛选范围找到与 “'+query+'” 语义高度相关的段落','sr-summary'));
      }
    }else{
      left.append(el('span','等待语义检索…','sr-summary'));
    }
    if(st){
      const badgeText=st.indexing
        ? (st.model+' · 建库中 '+st.indexed_books+'/'+st.total_books+' 本')
        : (st.model+' · '+st.indexed_books+'/'+st.total_books+' 本已索引');
      right.append(el('span',badgeText,'sr-model-badge'));
    }
  }

  const clearBtn=el('button','清空搜索','btn-link');
  clearBtn.type='button';
  clearBtn.onclick=()=>{
    $('#search').value='';
    searchTicket++;
    searchPending=false;
    lastSearchState=null;
    drawSearchResults();
    drawShelf();
  };
  right.append(clearBtn);
  head.append(left,right);
  panel.append(head);

  if(hasCur&&searchMode==='exact'){
    const matchedBooks=lastSearchState.matched_books||[];
    const hits=lastSearchState.hits||[];
    const metaMatches=matchedBooks.filter(b=>(b.match_fields||[]).some(f=>f!=='正文'));
    const showcaseBooks=hits.length===0?matchedBooks:metaMatches;
    if(showcaseBooks.length){
      const strip=el('div',null,'sr-exact-books');
      const bookLookup=new Map(library.map(b=>[b.id,b]));
      for(const mb of showcaseBooks.slice(0,12)){
        const full=bookLookup.get(mb.id);
        const startCid=full?(pref('obl.chapter.'+full.id)||full.start):'C001';
        const link=el('a',null,'sr-exact-book');
        link.href=url(mb.id,startCid);
        link.append(el('strong',mb.title));
        const metaParts=[];
        if(mb.author)metaParts.push(mb.author);
        if(mb.isbn)metaParts.push('ISBN '+mb.isbn);
        if(metaParts.length)link.append(el('small',metaParts.join(' · ')));
        for(const f of (mb.match_fields||[])){
          link.append(el('span',f,'match-badge '+(MATCH_FIELD_CLASS[f]||'')));
        }
        strip.append(link);
      }
      panel.append(strip);
    }
    if(hits.length){
      const list=el('div',null,'sr-list');
      const sideLabel={translation:'译文',original:'原文',title:'章节标题'};
      const terms=lastSearchState.terms||[];
      for(const hit of hits){
        const item=el('a',null,'hit-item');
        item.href=url(hit.book_id,hit.chapter_id,hit.block_id);
        const top=el('div',null,'hit-meta');
        top.append(
          el('strong',hit.book_title,'hit-book'),
          el('span','·','hit-sep'),
          el('span',hit.chapter_title,'hit-chapter'),
          el('span',sideLabel[hit.side]||hit.side,'hit-side '+hit.side),
          el('code',hit.block_id,'hit-id')
        );
        const snip=el('p',null,'hit-snippet');
        appendHighlightedText(snip,hit.snippet,terms);
        item.append(top,snip);
        list.append(item);
      }
      panel.append(list);
    }
  }else if(hasCur){
    if(lastSearchState.message&&(lastSearchState.hits||[]).length>0){
      panel.append(el('p',lastSearchState.message,'sr-note'));
    }
    const hits=lastSearchState.hits||[];
    if(hits.length){
      const list=el('div',null,'sr-list');
      const sideLabel={translation:'译文',original:'原文',overview:'书目概览'};
      for(const hit of hits){
        const item=el('a',null,'hit-item');
        item.href=url(hit.book_id,hit.chapter_id,hit.block_id);
        const top=el('div',null,'hit-meta');
        const scoreCls=hit.score>=0.84?'hit-score high':hit.score>=0.78?'hit-score mid':'hit-score';
        top.append(
          el('span',formatScorePct(hit.score),scoreCls),
          el('strong',hit.book_title,'hit-book'),
          el('span','·','hit-sep'),
          el('span',hit.chapter_title,'hit-chapter'),
          el('span',sideLabel[hit.side]||hit.side,'hit-side '+hit.side),
          el('code',hit.block_id,'hit-id')
        );
        const snip=el('p',hit.snippet,'hit-snippet');
        item.append(top,snip);
        list.append(item);
      }
      panel.append(list);
    }
  }
  panel.hidden=false;
}

function drawShelf(){
  const hasLocal=library.some(b=>b.local),hasSite=library.some(b=>!b.local);
  if(!hasLocal)shelf='site';else if(!hasSite)shelf='local';
  $('#shelves').hidden=!(hasLocal&&hasSite);
  for(const btn of $('#shelves').children)btn.setAttribute('aria-pressed',String(btn.dataset.shelf===shelf));

  const shelfBooks=library.filter(b=>!!b.local===(shelf==='local'));
  drawTagBar(shelfBooks);

  // Filter strictly by selected preset tags (NO exact substring filtering!).
  let visibleBooks=shelfBooks.filter(b=>{
    if(selectedTags.size===0)return true;
    const btags=b.tags||[];
    for(const t of selectedTags){if(!btags.includes(t))return false}
    return true;
  });

  // When a search has completed, filter & order cards strictly by backend search ranking.
  const rawQuery=$('#search').value.trim();
  const matchFieldsByBook=new Map();
  if(rawQuery&&isCurrentSearchResult(rawQuery)){
    const matched=lastSearchState.matched_book_ids||lastSearchState.book_ids||[];
    const rank=new Map(matched.map((id,idx)=>[id,idx]));
    visibleBooks=visibleBooks.filter(b=>rank.has(b.id));
    visibleBooks.sort((a,b)=>rank.get(a.id)-rank.get(b.id));
    if(searchMode==='exact'){
      for(const mb of (lastSearchState.matched_books||[])){
        matchFieldsByBook.set(mb.id,mb.match_fields||[]);
      }
    }
  }

  const grid=$('#grid');
  grid.replaceChildren();
  for(const b of visibleBooks){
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
    if(b.local&&b.editions&&b.editions.length>1){
      const select=el('select');
      select.setAttribute('aria-label',b.title+' · 译本');
      for(const name of b.editions)select.add(new Option(name,name));
      select.value=editionOf(b);
      select.onchange=()=>rememberPref('obl.edition.'+b.id,select.value);
      meta.append(select);
    }else meta.append(el('span',b.edition));

    a.append(cover,el('h3',b.title));
    card.append(a,meta);
    if(b.isbn){
      card.append(el('div','ISBN '+b.isbn,'card-isbn'));
    }
    const matchedFields=matchFieldsByBook.get(b.id);
    if(matchedFields&&matchedFields.length){
      const mRow=el('div',null,'card-match-row');
      mRow.append(el('span','命中：','card-match-label'));
      for(const f of matchedFields){
        mRow.append(el('span',f,'match-badge '+(MATCH_FIELD_CLASS[f]||'')));
      }
      card.append(mRow);
    }

    const canEditTags=!shelfOffline&&(b.local||admin);
    const bookTags=b.tags||[];
    if(bookTags.length||canEditTags){
      const tagRow=el('div',null,'card-tags');
      for(const t of bookTags){
        const badge=el('button',t,'tag-badge'+(selectedTags.has(t)?' active':''));
        badge.type='button';
        badge.title='按“'+t+'”筛选';
        badge.onclick=()=>{
          if(selectedTags.has(t))selectedTags.delete(t);else selectedTags.add(t);
          onFilterChange();
        };
        tagRow.append(badge);
      }
      if(canEditTags){
        const editBtn=el('button','信息','tag-edit-btn');
        editBtn.type='button';
        editBtn.title='编辑作者、ISBN 与分类标签';
        editBtn.setAttribute('aria-label','编辑《'+b.title+'》的书目信息与标签');
        editBtn.onclick=()=>openTagDialog(b);
        tagRow.append(editBtn);
      }
      card.append(tagRow);
    }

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
      btn.type='button';
      btn.onclick=async()=>{
        if(!confirm((b.public?'下架':'向所有访客开放')+'《'+b.title+'》的原文和 '+b.edition+' 译文？'))return;
        try{await api('book/'+b.id,'PUT',{public:!b.public});await route()}catch(e){message(e.message)}
      };
      card.append(btn);
    }
    grid.append(card);
  }
  $('#amount').textContent=grid.childElementCount+' 本';
  $('#empty').hidden=!!grid.childElementCount;
}

function runSearch(immediate=false){
  clearTimeout(searchDebounce);
  const query=$('#search').value.trim();
  if(!query){
    searchTicket++;
    searchPending=false;
    lastSearchState=null;
    drawSearchResults();
    drawShelf();
    return;
  }
  const curTicket=++searchTicket;
  const reqMode=searchMode;
  const reqField=exactField;
  searchPending=true;
  drawSearchResults();

  const exec=async()=>{
    try{
      const params=new URLSearchParams({q:query,mode:reqMode,shelf});
      if(reqMode==='exact')params.set('field',reqField);
      if(selectedTags.size>0)params.set('tags',[...selectedTags].join(','));
      const data=await api('search?'+params.toString());
      if(curTicket!==searchTicket)return;
      searchPending=false;
      lastSearchState=data;
      if(data.index_status){
        indexStatus=data.index_status;
        lastIndexedCount=data.index_status.indexed_books;
        renderIndexStatusPill();
        if(data.index_status.indexing&&!statusPollTimer){
          statusPollTimer=setTimeout(pollSearchStatus,2500);
        }
      }
      drawShelf();
      drawSearchResults();
    }catch(err){
      if(curTicket===searchTicket){
        searchPending=false;
        message(err.message);
        drawSearchResults();
      }
    }
  };

  if(immediate)exec();
  else searchDebounce=setTimeout(exec,reqMode==='exact'?180:350);
}

function onFilterChange(){
  if($('#search').value.trim()){
    runSearch(true);
  }else{
    drawShelf();
    drawSearchResults();
  }
}

// ---------- Tag Editor Modal ----------
function buildTagCheckboxes(container, initialTags){
  container.replaceChildren();
  const initial=new Set(initialTags||[]);
  for(const tag of presetTags){
    const label=el('label',null,'tag-check-item');
    const cb=el('input');
    cb.type='checkbox';
    cb.value=tag;
    cb.checked=initial.has(tag);
    label.append(cb,el('span',tag));
    container.append(label);
  }
}

function readCheckedTags(container){
  return [...container.querySelectorAll('input[type=checkbox]:checked')].map(cb=>cb.value);
}

function openTagDialog(book){
  editingTagBook=book;
  $('#tagDialogBook').textContent='《'+book.title+'》';
  $('#metaAuthor').value=book.author||'';
  $('#metaIsbn').value=book.isbn||'';
  $('#tagDialogError').textContent='';
  buildTagCheckboxes($('#tagCheckList'),book.tags);
  $('#tagDialog').showModal();
}

$('#tagForm').onsubmit=async e=>{
  e.preventDefault();
  if(!editingTagBook)return;
  const author=$('#metaAuthor').value.trim();
  const isbn=$('#metaIsbn').value.trim();
  const tags=readCheckedTags($('#tagCheckList'));
  $('#tagSaveBtn').disabled=true;
  $('#tagDialogError').textContent='';
  try{
    const res=await api('book/'+encodeURIComponent(editingTagBook.id)+'/metadata','PUT',{author,isbn,tags});
    editingTagBook.author=res.author||'';
    editingTagBook.isbn=res.isbn||'';
    editingTagBook.tags=res.tags||[];
    $('#tagDialog').close();
    onFilterChange();
    message('已更新《'+editingTagBook.title+'》的书目信息与标签');
  }catch(err){
    $('#tagDialogError').textContent=err.message;
  }finally{
    $('#tagSaveBtn').disabled=false;
  }
};

// ---------- Upload Book Modal ----------
async function refreshUploadStatus(){
  if(shelfOffline){
    uploadStatus=null;
    $('#openUpload').hidden=true;
    return;
  }
  try{
    uploadStatus=await api('library/upload/status');
    $('#openUpload').hidden=!(uploadStatus&&uploadStatus.enabled);
  }catch{
    uploadStatus=null;
    $('#openUpload').hidden=true;
  }
}

function renderGhBanner(){
  const banner=$('#uploadGhStatus');
  banner.replaceChildren();
  if(!uploadStatus){
    banner.hidden=true;
    return;
  }
  banner.hidden=false;
  const gh=uploadStatus.gh||{};
  banner.className='gh-banner '+(gh.authenticated?'ok':'warn');
  const dot=el('span',null,'gh-dot');
  const txt=el('span',gh.message+(gh.authenticated?' · 上游：'+uploadStatus.upstream_repo:''));
  banner.append(dot,txt);
}

function showUploadStep(step){
  $('#uploadStep1').hidden=step!==1;
  $('#uploadStep2').hidden=step!==2;
  $('#uploadStep3').hidden=step!==3;
}

function updateSubmitBtnState(){
  const submitPr=$('#upSubmitPr').checked;
  $('#upRightsRow').hidden=!submitPr;
  $('#uploadSubmitBtn').textContent=submitPr?'保存并提交 PR':'仅保存到本机书库';
}

function openUploadDialog(){
  activeStage=null;
  $('#uploadFileInput').value='';
  $('#uploadStep1Error').textContent='';
  $('#uploadStep2Error').textContent='';
  $('#uploadDropTitle').textContent='点击选择或拖拽书本文件到此处';
  renderGhBanner();
  showUploadStep(1);
  $('#uploadDialog').showModal();
  refreshUploadStatus().then(renderGhBanner);
}

async function handleSelectedUploadFile(file){
  if(!file)return;
  $('#uploadStep1Error').textContent='';
  $('#uploadDropTitle').textContent='正在解析与校验《'+file.name+'》…';
  try{
    const resp=await fetch('/api/library/upload/preview?filename='+encodeURIComponent(file.name),{
      method:'POST',
      headers:{
        'Content-Type':'application/octet-stream',
        'X-OBL':'1',
        'X-Upload-Filename':encodeURIComponent(file.name)
      },
      body:file,
      cache:'no-store'
    });
    const data=await resp.json().catch(()=>({}));
    if(!resp.ok)throw Error(typeof data.detail==='string'?data.detail:'文件解析失败');

    activeStage=data;
    $('#uploadStatsText').textContent=
      data.format.toUpperCase()+' · '+data.chapter_count+' 章 · '+data.block_count+' 段 · '
      +(data.has_cover?'含封面':'无封面')+(data.has_translation?' · 含译文':' · 纯原文');

    const conflictBox=$('#uploadConflict');
    if(data.conflict&&data.conflict_reason){
      conflictBox.textContent=data.conflict_reason;
      conflictBox.hidden=false;
    }else conflictBox.hidden=true;

    const warnBox=$('#uploadWarnings');
    warnBox.replaceChildren();
    if(data.warnings&&data.warnings.length){
      warnBox.append(el('strong','预检提示（'+data.warnings.length+'）'));
      const ul=el('ul');
      for(const w of data.warnings.slice(0,8))ul.append(el('li',w));
      warnBox.append(ul);
      warnBox.hidden=false;
    }else warnBox.hidden=true;

    $('#upTitle').value=data.title||'';
    $('#upAuthor').value=data.author||'';
    $('#upIsbn').value=data.isbn||'';
    $('#upEdition').value=data.edition||'V1';
    buildTagCheckboxes($('#upTagChecks'),data.tags||[]);

    $('#upPreviewChapter').textContent=(data.preview?.chapter_id||'')+' · '+(data.preview?.chapter_title||'');
    const prevWrap=$('#upPreviewBlocks');
    prevWrap.replaceChildren();
    const kindNames={heading:'标题',paragraph:'正文',quote:'引文',list:'列表',figure:'插图',note:'注释',table:'表格',caption:'图注',gap:'空档'};
    for(const blk of (data.preview?.blocks||[])){
      const row=el('div',null,'prev-block kind-'+blk.kind);
      row.append(el('span',kindNames[blk.kind]||blk.kind,'prev-kind'));
      const content=el('div',null,'prev-text');
      content.append(el('p',blk.text||''));
      if(blk.translated)content.append(el('p',blk.translated,'prev-tr'));
      row.append(content);
      prevWrap.append(row);
    }

    const canPr=!!(uploadStatus&&uploadStatus.gh&&uploadStatus.gh.authenticated);
    $('#upSubmitPr').checked=canPr;
    $('#upSubmitPr').disabled=!canPr;
    $('#upSubmitPrLabel').textContent=
      '同时自动 Fork 并提交 Pull Request 至 '+(uploadStatus?.upstream_repo||'Jangtsorngnan/openbook-library')
      +(canPr?'':'（本机 gh 未登录，仅可保存到本机）');
    $('#upRights').checked=false;
    $('#uploadStep2Error').textContent='';
    updateSubmitBtnState();
    showUploadStep(2);
  }catch(err){
    $('#uploadDropTitle').textContent='点击选择或拖拽书本文件到此处';
    $('#uploadStep1Error').textContent=err.message;
  }
}

$('#openUpload').onclick=openUploadDialog;
$('#uploadDropzone').onclick=()=>$('#uploadFileInput').click();
$('#uploadDropzone').onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();$('#uploadFileInput').click()}};
$('#uploadFileInput').onchange=e=>{const f=e.target.files?.[0];if(f)handleSelectedUploadFile(f)};
$('#uploadDropzone').ondragover=e=>{e.preventDefault();$('#uploadDropzone').classList.add('dragover')};
$('#uploadDropzone').ondragleave=()=>$('#uploadDropzone').classList.remove('dragover');
$('#uploadDropzone').ondrop=e=>{
  e.preventDefault();
  $('#uploadDropzone').classList.remove('dragover');
  const f=e.dataTransfer?.files?.[0];
  if(f)handleSelectedUploadFile(f);
};
$('#uploadRechoose').onclick=$('#uploadBackBtn').onclick=()=>{
  $('#uploadFileInput').value='';
  $('#uploadDropTitle').textContent='点击选择或拖拽书本文件到此处';
  $('#uploadStep1Error').textContent='';
  showUploadStep(1);
};
$('#upSubmitPr').onchange=updateSubmitBtnState;

$('#uploadStep2').onsubmit=async e=>{
  e.preventDefault();
  if(!activeStage)return;
  const submitPr=$('#upSubmitPr').checked;
  const rights=$('#upRights').checked;
  if(submitPr&&!rights){
    $('#uploadStep2Error').textContent='提交 Pull Request 前，请先勾选分享授权确认';
    return;
  }
  $('#uploadStep2Error').textContent='';
  $('#uploadSubmitBtn').disabled=true;
  $('#uploadSubmitBtn').textContent=submitPr?'正在入库并创建 PR…':'正在保存到本机书库…';
  try{
    const res=await api('library/upload/submit','POST',{
      stage_id:activeStage.stage_id,
      title:$('#upTitle').value.trim(),
      author:$('#upAuthor').value.trim(),
      isbn:$('#upIsbn').value.trim(),
      edition:$('#upEdition').value.trim()||'V1',
      tags:readCheckedTags($('#upTagChecks')),
      rights_confirmed:rights,
      submit_pr:submitPr
    });
    $('#upDoneTitle').textContent='《'+res.title+'》已成功入库';
    $('#upDoneDesc').textContent='已保存至本机书库并开始后台增量构建语义向量索引'+(res.tags?.length?'（标签：'+res.tags.join('、')+'）':'')+'。';
    if(res.pr_url){
      $('#upDonePrLink').href=res.pr_url;
      $('#upDonePrLink').textContent=res.pr_url;
      $('#upDonePrMeta').textContent='Fork: '+(res.fork_repo||'')+' · 分支: '+(res.branch||'');
      $('#upDonePrWrap').hidden=false;
    }else{
      $('#upDonePrWrap').hidden=true;
    }
    $('#upDoneRead').href=url(res.book_id,activeStage.start||'C001');
    showUploadStep(3);
    shelf='local';
    await route();
    pollSearchStatus();
  }catch(err){
    $('#uploadStep2Error').textContent=err.message;
  }finally{
    $('#uploadSubmitBtn').disabled=false;
    updateSubmitBtnState();
  }
};
$('#upDoneClose').onclick=()=>$('#uploadDialog').close();
$('#upDoneRead').onclick=()=>$('#uploadDialog').close();

document.addEventListener('click',e=>{
  const closeBtn=e.target.closest('dialog [data-close]');
  if(closeBtn){
    const dlg=closeBtn.closest('dialog');
    if(dlg&&dlg.open)dlg.close();
  }
});

// ---------- Routing ----------
async function route(){
  const current=++ticket, requestedHash=location.hash;
  let redirecting=false;
  if(renderedHash!==null&&requestedHash!==renderedHash&&!$('#reader').hidden)Reader.setTransition(true);
  try{
    const state=await api('books');
    if(current!==ticket)return;
    admin=state.admin;
    library=state.books;
    if(Array.isArray(state.preset_tags)&&state.preset_tags.length)presetTags=state.preset_tags;
    shelfOffline=state.offline===true;
    $('#account').hidden=shelfOffline;
    refreshUploadStatus();
    pollSearchStatus();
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
      $('#shelf').hidden=false;document.title='OpenBook Project';drawShelf();drawSearchResults();scrollTo(0,0);return;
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
  shelf=e.target.dataset.shelf;
  selectedTags.clear();
  $('#search').value='';
  searchTicket++;
  searchPending=false;
  lastSearchState=null;
  drawShelf();
  drawSearchResults();
};
$('#searchModes').onclick=e=>{
  const btn=e.target.closest('button[data-mode]');
  if(!btn)return;
  const nextMode=btn.dataset.mode==='exact'?'exact':'semantic';
  if(nextMode===searchMode)return;
  searchMode=nextMode;
  rememberPref('obl.searchMode',searchMode);
  lastSearchState=null;
  syncSearchControls();
  if($('#search').value.trim())runSearch(true);
  else{drawShelf();drawSearchResults()}
};
$('#exactFieldBar').onclick=e=>{
  const btn=e.target.closest('button[data-field]');
  if(!btn)return;
  const nextField=btn.dataset.field||'all';
  if(nextField===exactField)return;
  exactField=nextField;
  lastSearchState=null;
  syncSearchControls();
  if($('#search').value.trim())runSearch(true);
  else{drawShelf();drawSearchResults()}
};
$('#search').oninput=()=>runSearch(false);
$('#search').onkeydown=e=>{if(e.key==='Enter'){e.preventDefault();runSearch(true)}};
window.onhashchange=()=>{document.querySelectorAll('dialog[open]').forEach(d=>d.close());route()};

syncSearchControls();
route();
