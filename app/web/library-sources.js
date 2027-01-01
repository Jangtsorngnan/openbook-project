(() => {
  const dialog=$('#sourcesDialog'), picker=$('#sourcePicker'), privatePicker=$('#privateSourcePicker');
  const catalogSourcePref='obl.catalogSource', privateSourcePref='obl.privateSource';
  privatePicker.onchange=()=>{rememberPref(privateSourcePref,privatePicker.value);syncPrivateSource();};
  const status=$('#sourcesStatus'), results=$('#catalogBooks');
  const labels={official:'官方',community:'社区',custom:'非官方'};
  function appendSourceOption(select,source){
    const name=labels[source.kind]+(source.category?' · '+source.category:'');
    let group=Array.from(select.children).find(child=>child.tagName==='OPTGROUP'&&child.label===name);
    if(!group){group=el('optgroup');group.label=name;select.append(group)}
    const option=el('option',source.name+(source.kind==='custom'?'（非官方）':''));
    option.value=source.id;option.title=source.description||'';group.append(option);
  }
  let sources=[], copies=[], page=0, generation=0, searchTimer;
  let busy=false, visible=false, reopen=false, lastQuery;
  const resource=(id=picker.value)=>'libraries/'+encodeURIComponent(id);
  const bytesLabel=bytes=>bytes>=1048576?(bytes/1048576).toFixed(1)+' MB':Math.ceil(bytes/1024)+' KB';

  function button(text, action, name) {
    const control=el('button',text);
    control.type='button';
    control.setAttribute('aria-label',name);
    control.onclick=action;
    return control;
  }

  function read(id) {
    const book=library.find(book=>book.id===id&&book.local);
    if(!book){message('副本暂不可用，请刷新书架');return}
    if(dialog.open)dialog.close();
    selectShelf('local');
    $('#search').value='';resetShelfFilters();
    location.hash=url(id,pref('obl.chapter.'+id)||book.start,'private');
  }

  function drawCopies() {
    const list=$('#downloadedBooks');
    list.replaceChildren();
    for(const copy of copies) {
      const row=el('li'), meta=el('div');
      meta.append(el('strong',copy.title),el('small',copy.source_name+' · '+bytesLabel(copy.bytes)));
      const actions=el('div',null,'options');
      if(copy.available)actions.append(button('阅读',()=>read(copy.id),copy.title+' · 阅读'));
      actions.append(button('移除副本',()=>mutate('正在移除…',async()=>{
        await api('libraries/copies/'+encodeURIComponent(copy.id),'DELETE');
        await route();
        await loadSources();
        drawCopies();
      },'已移除下载副本'),copy.title+' · 移除副本'));
      row.append(meta,actions);list.append(row);
    }
    if(!copies.length)list.append(el('li','暂无下载副本'));
  }

  function syncPrivateSource(){
    const selected=sources.find(s=>s.id===privatePicker.value);
    $('#sourceAddress').textContent=[selected?.url,selected?.description].filter(Boolean).join(' · ');
    $('#removeSource').disabled=!selected||selected.removable===false;
  }

  async function loadSources(preferred=picker.value||pref(catalogSourcePref),privatePreferred=privatePicker.value||pref(privateSourcePref)) {
    const data=await api('libraries');
    sources=data.sources;
    copies=data.copies;
    picker.replaceChildren();privatePicker.replaceChildren();
    for(const source of sources) {
      appendSourceOption(picker,source);appendSourceOption(privatePicker,source);
    }
    picker.value=sources.find(s=>s.id===preferred)?.id||sources.find(s=>s.kind==='official')?.id||sources[0]?.id||'';
    privatePicker.value=sources.find(s=>s.id===privatePreferred)?.id||sources[0]?.id||'';
    syncPrivateSource();
    const selected=sources.find(s=>s.id===picker.value);
    picker.disabled=$('#refreshCatalog').disabled=!selected;
    return selected;
  }

  function catalogCard(book,source) {
    const path=resource(source)+'/books/'+encodeURIComponent(book.book_id);
    const local=library.find(b=>b.local&&b.id===book.id);
    const card=bookCard({...book,cover:local?local.cover:book.cover},{
      catalog:true,coverUrl:local?null:'/api/'+path+'/cover'
    });
    const actions=el('div',null,'catalog-actions');
    if(local)actions.append(button('阅读',()=>read(book.id),book.title+' · 阅读'));
    const update=local?.storage==='folder'?local.source_revision!==book.revision:book.update;
    if(!local||update){
      const action=local?'更新':'获取';
      const download=button(action,()=>mutate('正在'+action+'《'+book.title+'》…',async()=>{
        const store=await browserApi();
        if((await store?.directoryStatus())?.configured){
          const descriptor=sources.find(item=>item.id===source);
          if(!descriptor)throw Error('请先刷新书库来源');
          const {saveCatalogBookToFolder}=await sourceModule();
          await saveCatalogBookToFolder(store,descriptor,book);
          localReader=null;
        }else await api(path,'POST',{revision:book.revision});
        await route();
        await loadSources(source);
        if(visible)await drawCatalog();
      },'《'+book.title+'》已保存到私人书架'),book.title+' · '+action);
      download.disabled=!book.available;
      actions.append(download);
      if(!book.available)actions.append(el('small','超过体积上限'));
    }
    // The explicit button owns the keyboard action. A pointer on the
    // cover or title performs that same action, never a pending update.
    const primary=actions.firstElementChild;
    if(!primary.disabled){
      const link=card.querySelector('.book-link');
      link.classList.add('actionable');
      link.onclick=()=>primary.click();
    }
    card.append(actions);
    return card;
  }

  function query(){
    const field=searchScope();
    return new URLSearchParams({q:$('#search').value,field:field==='content'?'all':field,
      language:$('#searchLanguage').value}).toString();
  }

  function clearResults(){
    ++generation;
    clearTimeout(searchTimer);
    results.replaceChildren();
    $('#catalogPages').hidden=true;
    if(visible)$('#amount').textContent='';
  }

  // The same filter applies to the separate site grid and the active subscription.
  function syncCatalogLanguages(listed=[]){
    syncLanguageFilter(library.filter(b=>!b.local&&!b.offlineSaved),listed);
  }
  async function drawCatalog(){
    if(!visible)return;
    const current=++generation,source=picker.value;
    lastQuery=query();
    if(!source){
      clearResults();
      syncCatalogLanguages();
      status.textContent='暂无书库，请在「更多」中添加来源';
      return;
    }
    let data;
    try{
      data=await api(resource(source)+'/catalog?'+lastQuery+'&page='+page);
    }catch(error){
      if(current===generation&&visible)throw error;
      return;
    }
    if(current!==generation||!visible)return;
    if(!ipcLab)await sourceModule().then(m=>m.migrateCatalogIdentity(source,data.books)).catch(()=>{});
    if(current!==generation||!visible)return;
    try{favorites=JSON.parse(pref('obl.favorites')||'{}')||{}}catch{}
    syncCatalogLanguages(data.languages);
    results.replaceChildren(...data.books.map(book=>catalogCard(book,source)));
    if(!data.cached)results.append(el('li','请在「更多」中刷新目录'));
    else if(!data.books.length)results.append(el('li','没有符合条件的图书'));
    const selected=sources.find(s=>s.id===source);
    const label=selected&&selected.id!==sources[0]?.id?' · '+selected.name:'';
    $('#amount').textContent=data.cached?data.total+' 本'+label:'';
    const pages=Math.ceil(data.total/(data.page_size||1));
    $('#catalogPages').hidden=pages<=1;
    $('#previousCatalogPage').disabled=page===0;
    $('#nextCatalogPage').disabled=page+1>=pages;
    $('#catalogPage').textContent=(page+1)+' / '+pages;
  }

  async function mutate(pending,action,success=''){
    if(busy)return;
    busy=true;
    $('#publicCatalog').setAttribute('aria-busy','true');
    const output=dialog.open?$('#copiesStatus'):status;
    output.textContent=pending;
    const controls=document.querySelectorAll('#sourceBrowse,#catalogPages,#catalogBooks,#downloadedBooks,#sourcesButton');
    controls.forEach(control=>control.inert=true);
    try{
      await action();
      if(output.textContent===pending)output.textContent=success;
    }catch(error){
      output.textContent=error.message;
      // Preserve the rendered cache when a refresh/update fails. Direct GitHub
      // fallback is for the initial unavailable official catalog, not an existing shelf.
      if(visible&&!dialog.open&&!results.querySelector('.card')&&sources[0]?.id===picker.value)window.openDirectCatalogFallback?.();
    }finally{
      controls.forEach(control=>control.inert=false);
      busy=false;
      $('#publicCatalog').removeAttribute('aria-busy');
      if(visible&&reopen)openSource();
      else if(visible&&lastQuery!==query())search();
      else if(visible)restoreShelfAnchor();
    }
  }

  async function refresh(){
    const source=picker.value;
    if(!source)return;
    await api(resource(source)+'/catalog','POST');
    await loadSources(source);
    page=0;
    await drawCatalog();
  }

  function openSource(preferred=picker.value||pref(catalogSourcePref)){
    reopen=busy;
    if(busy)return;
    clearResults();
    page=0;
    lastQuery=query();
    mutate('正在获取目录…',async()=>{
      const selected=await loadSources(preferred);
      if(!visible)return;
      if(selected&&!selected.cached&&!ipcLab)await refresh();
      else await drawCatalog();
    });
  }

  function search(){
    if(busy||!visible)return;
    ++generation;
    clearTimeout(searchTimer);
    searchTimer=setTimeout(()=>drawCatalog().catch(error=>status.textContent=error.message),160);
  }
  window.showLibraryCatalog=()=>{
    if(!visible){visible=true;openSource()}
    else if(lastQuery!==query()){page=0;search()}
  };
  window.hideLibraryCatalog=()=>{
    if(visible){visible=false;reopen=false;clearResults()}
  };
  async function browserSources(preferred=privatePicker.value||pref(privateSourcePref)){
    const local=await browserApi();
    if(!local){$('#copiesStatus').textContent='浏览器存储不可用；请使用本地安装程序。';return}
    sources=await local.subscriptions();copies=[];
    privatePicker.replaceChildren();
    for(const source of sources)appendSourceOption(privatePicker,source);
    privatePicker.value=sources.find(s=>s.id===preferred)?.id||sources[0]?.id||'';
    syncPrivateSource();
    $('#downloadedBooks').replaceChildren();
    if(shelf==='catalog')return;
    for(const book of (await local.books()).filter(b=>b.storage!=='folder')){
      const row=el('li');row.append(el('span',book.title),button('移除副本',async()=>{await local.removeBook(book.id);await route();await browserSources()},book.title+' · 移除副本'));$('#downloadedBooks').append(row);
    }
  }
  async function browserImport(input){
    const local=await browserApi();
    if(!local)return;
    try{const ids=await local.importFiles([...input.files]);OpenBookOffline.send('shell').catch(()=>{});localReader=null;await route();if(browserMode)await browserSources();else{await loadSources();drawCopies()}$('#copiesStatus').textContent=ids.length+' 本已加入所选书库'}
    catch(e){localReader=null;await route().catch(()=>{});$('#copiesStatus').textContent=e.message}finally{input.value=''}
  }
  async function refreshDirectoryUI(){
    const details=$('#privateDirectory'),supported=typeof window.showDirectoryPicker==='function';
    const local=supported?await browserApi():null;
    details.hidden=!local;$('#directoryUnavailable').hidden=!!local;if(!local)return;
    const state=await local.directoryStatus();
    $('#directoryName').hidden=!state.configured;
    $('#directoryName').textContent=state.name;
    $('#directoryStatus').textContent=state.configured?(state.permission==='granted'?'已授权':'需要重新授权'):'尚未选择文件夹';
    $('#directoryChoose').textContent=state.configured?'更换书库':'选择书库';
    $('#importActions').hidden=state.permission!=='granted';
    $('#directoryAuthorize').hidden=!state.configured||state.permission==='granted';
    $('#directorySync').hidden=!state.configured||state.permission!=='granted';
    $('#directoryForget').hidden=!state.configured;
  }
  let choosingDirectory=false;
  async function updateDirectory(action,{returnToShelf=false}={}){
    if(choosingDirectory)return;
    choosingDirectory=true;
    const details=$('#privateDirectory'),status=$('#copiesStatus');
    status.textContent='正在读取本地书库…';
    details.querySelectorAll('button').forEach(b=>b.disabled=true);
    try{
      const local=await browserApi();if(!local)throw Error('当前浏览器存储不可用');
      const result=await action(local);
      const summary=result
        ?(result.ids.length?'已读取 '+result.ids.length+' 本书':'此文件夹没有找到可读书稿')+
          (result.skipped.length?'，跳过 '+result.skipped.length+' 本（'+result.skipped[0]+'）':'')
        :'已断开书库';
      const showShelf=!result||(returnToShelf&&result.ids.length&&!result.skipped.length);
      if(showShelf){
        selectShelf('local');$('#search').value='';resetShelfFilters();$('#advancedSearch').open=false;
        if(dialog.open)dialog.close();
        message(summary);
      }else status.textContent=summary;
      localReader=null;OpenBookOffline.send('shell').catch(()=>{});await route();
      await refreshDirectoryUI();
    }catch(e){status.textContent=e.message||String(e);await refreshDirectoryUI().catch(()=>{});}
    finally{choosingDirectory=false;details.querySelectorAll('button').forEach(b=>b.disabled=false);}
  }
  $('#directoryChoose').onclick=async()=>{
    // Call the picker before any awaited operation to retain user activation.
    let handle;
    try{handle=await window.showDirectoryPicker({mode:'readwrite',id:'openbook-private'});}
    catch(e){$('#copiesStatus').textContent=e.name==='AbortError'?'未完成文件夹选择或授权':e.message;return;}
    await updateDirectory(async local=>{await local.setDirectory(handle);return local.syncDirectory();},{returnToShelf:true});
  };
  $('#directoryAuthorize').onclick=()=>updateDirectory(async local=>{await local.requestDirectoryAccess();return local.syncDirectory();},{returnToShelf:true});
  $('#directorySync').onclick=()=>updateDirectory(local=>local.syncDirectory());
  $('#directoryForget').onclick=()=>updateDirectory(local=>local.forgetDirectory());
  let work=null,request=null;
  const workStatus=$('#workStatus'),workPreview=$('#workPreview');
  function resetWork(){
    request?.abort();request=null;work=null;workPreview.hidden=true;workStatus.textContent='';
    $('#workForm button').disabled=false;
  }
  dialog.addEventListener('close',()=>{resetWork();$('#workForm').reset()});
  $('#workForm').oninput=resetWork;
  $('#workForm').onsubmit=event=>{
    event.preventDefault();previewWork(new FormData(event.currentTarget).get('url').trim());
  };
  $('#workFile').onchange=e=>{
    const file=e.target.files[0];if(!file)return;
    e.target.value='';$('#workForm').reset();previewWork(file);
  };
  async function previewWork(input){
    resetWork();
    if(ipcLab&&(!nativeCatalogEnabled||shelf!=='local'||typeof input==='string'||!input||!/\.txt$/i.test(input.name))){
      workStatus.textContent='仅支持私人书架的本地 TXT 文件';return;
    }
    const controller=request=new AbortController();
    const timer=setTimeout(()=>controller.abort(),16000);
    $('#workForm button').disabled=true;workStatus.textContent='正在读取…';
    try{
      const {readWork}=await import('./text-sources.js?v=9');
      const result=await readWork(input,controller.signal);
      if(request!==controller)return;
      // The native IPC body limit is 4 MiB. Reserve room for reader metadata
      // and reject pathological single-paragraph chapters before packaging.
      if(ipcLab&&[...result.files].some(([path,bytes])=>path.startsWith('数据/原文/')&&bytes.byteLength>1024*1024))
        throw Error('单章内容超过移动端上限，请按段落或章节拆分 TXT 再导入');
      work=result;
      workPreview.querySelector('strong').textContent=[work.summary.title,work.summary.author].filter(Boolean).join(' · ');
      workPreview.querySelector('p').textContent=work.preview;
      workPreview.querySelector('small').textContent=[work.summary.public_source,work.summary.processing_status==='raw'?'未清洗':'程序初洗',work.summary.public_source==='维基文库'?(work.summary.source_pages?'目录下 '+work.summary.source_pages+' 篇正文':'仅本页正文'):''].filter(Boolean).join(' · ');
      workPreview.hidden=false;workStatus.textContent='';
    }catch(e){if(request===controller)workStatus.textContent=controller.signal.aborted?'读取超时，请稍后重试':e instanceof SyntaxError?'文件格式有误':e instanceof TypeError?'读取失败，请检查链接或文件':e.message}
    finally{clearTimeout(timer);if(request===controller)$('#workForm button').disabled=false;}
  }
  $('#zipWork').onclick=async()=>{
    if(ipcLab)return;
    const item=work;if(!item)return;
    try{
      const {portableBook}=await import('./browser-library.js?v=15');
      const zip=await portableBook(item);
      if(work!==item)return;
      const a=el('a');a.href=URL.createObjectURL(zip);a.download=item.summary.title+'.zip';a.click();
      setTimeout(()=>URL.revokeObjectURL(a.href),30000);
    }catch(e){workStatus.textContent=e.message}
  };
  $('#saveWork').onclick=async()=>{
    const item=work;if(!item)return;
    const btn=$('#saveWork');btn.disabled=true;
    if(ipcLab){$('#workFile').disabled=true;$('#nativeZip').disabled=true;}
    try{
      if(ipcLab){
        if(!nativeCatalogEnabled||shelf!=='local'||busy)throw Error('请等待当前书库操作完成');
        const {portableBook}=await import('./browser-library.js?v=15');
        const zip=await portableBook(item);
        if(work!==item||!dialog.open||shelf!=='local')return;
        await OpenBookTransport.importPackage(zip);
        await route();
        if(work===item)workStatus.textContent='已导入私人书架';
        return;
      }
      const local=await browserApi();
      if(!local||(await local.directoryStatus()).permission!=='granted')throw Error('请先授权本地书库，或直接下载书籍包');
      if(work!==item)return;
      const destination=local.captureDestination();
      if((await local.books()).some(b=>b.id===item.id))throw Error('本地书库已有此版本');
      if(work!==item)return;
      await local.saveBook({...item,destination});
      localReader=null;dialog.close();selectShelf('local');folders.local();await route();
      message('已存到本地书库');
    }catch(e){if(work===item)workStatus.textContent=e.message}
    finally{
      btn.disabled=false;
      if(ipcLab){$('#workFile').disabled=false;$('#nativeZip').disabled=false;}
    }
  };
  $('#nativeZip').onchange=event=>{
    const input=event.target,file=input.files[0];
    input.value='';
    if(!ipcLab||!nativeCatalogEnabled||!file||busy)return;
    mutate('正在校验书籍包…',async()=>{
      await OpenBookTransport.importPackage(file);
      await route();
    },'已导入私人书架');
  };
  $('#importLocalBooks').onchange=e=>browserImport(e.target);
  $('#importLocalFiles').onchange=e=>browserImport(e.target);
  $('#sourcesButton').onclick=()=>{
    $('#copiesStatus').textContent='';
    const personal=shelf==='local';
    if(ipcLab&&!nativeCatalogEnabled)return;
    $('#sourcesTitle').textContent=personal?'导入与订阅':'添加订阅';
    $('#sourceCopies').hidden=!personal;
    $('#nativeImport').hidden=!ipcLab||!nativeCatalogEnabled||!personal;
    $('#browserImport').hidden=ipcLab||!personal;
    $('#sourceOptions').open=!personal;
    $('#clearCatalog').hidden=browserMode;
    $('#importWork').hidden=!personal||(ipcLab&&!nativeCatalogEnabled);
    if(ipcLab){
      $('#importWork summary').textContent='本地 TXT 导入';
      $('#workFile').accept='.txt,text/plain';
      $('#importWork .work-local small').textContent='TXT · 8 MiB 以内，过长章节请分拆';
      $('#workForm').hidden=true;
      $('#zipWork').hidden=true;
    }
    dialog.showModal();
    if(personal&&!ipcLab)refreshDirectoryUI().catch(()=>{});
    if(browserMode)browserSources().catch(e=>$('#copiesStatus').textContent=e.message);
    else mutate('正在读取…',async()=>{await loadSources();drawCopies()});
  };
  // Reuse the existing login and advanced-search area. Registration stays a
  // maintainer Git/configuration workflow; this panel only pauses or restores.
  const sourceAdmin=el('details');sourceAdmin.id='publicSourceAdmin';sourceAdmin.hidden=true;
  sourceAdmin.append(el('summary','管理公共来源'));
  const adminNotice=el('p');adminNotice.setAttribute('role','status');
  const adminRows=el('ul');sourceAdmin.append(adminNotice,adminRows);
  $('#advancedSearch .search-options').append(sourceAdmin);
  async function loadPublicManagement(){
    adminNotice.textContent='正在读取…';adminRows.replaceChildren();
    try{
      const data=await serverApi('public-sources/manage');
      for(const source of data.sources){
        const row=el('li');row.append(el('span',[source.category,source.name].filter(Boolean).join(' · ')));
        if(source.description)row.append(el('small',source.description));
        const disabled=source.status==='disabled';
        const action=button(disabled?'恢复':'停用',async()=>{
          action.disabled=true;
          try{
            await serverApi('public-sources/manage','PUT',{id:source.id,status:disabled?'active':'disabled'});
            const target=new URL(location.href);
            if(!disabled&&target.searchParams.get('source')===source.id){
              target.searchParams.delete('source');target.hash='';location.assign(target)
            }else location.reload();
          }catch(error){adminNotice.textContent=error.message;action.disabled=false}
        },source.name+' · '+(disabled?'恢复':'停用'));
        row.append(action);adminRows.append(row);
      }
      adminNotice.textContent=data.sources.length?'仅影响公共收录，个人已下载书籍不会删除。':'暂无登记分仓';
    }catch(error){adminNotice.textContent=error.message}
  }
  sourceAdmin.ontoggle=()=>{if(sourceAdmin.open&&!sourceAdmin.hidden)loadPublicManagement()};
  function syncPublicManagement(){
    sourceAdmin.hidden=!OpenBookShelf.isAdmin()||OpenBookShelf.getShelf()!=='catalog';
    if(sourceAdmin.hidden){sourceAdmin.open=false;adminRows.replaceChildren();}
  }
  window.addEventListener('openbook:state',syncPublicManagement);
  $('#shelves').addEventListener('click',()=>queueMicrotask(syncPublicManagement));
  $('#closeSources').onclick=()=>dialog.close();
  picker.onchange=()=>{
    rememberPref(catalogSourcePref,picker.value);
    $('#search').value='';resetShelfFilters();
    openSource();
    searchShelf();
  };
  $('#refreshCatalog').onclick=()=>mutate('正在刷新目录…',refresh,'目录已更新');
  function turnPage(delta){
    mutate('正在读取…',async()=>{
      page+=delta;
      try{await drawCatalog()}catch(error){page-=delta;throw error}
    });
  }
  $('#previousCatalogPage').onclick=()=>turnPage(-1);
  $('#nextCatalogPage').onclick=()=>turnPage(1);
  $('#addSource').onsubmit=event=>{
    event.preventDefault();
    const form=event.currentTarget;
    const input=Object.fromEntries(new FormData(form));
    if(browserMode){(async()=>{
      try{const local=await browserApi();const added=await local.addSubscription(input.name,input.url);rememberPref(privateSourcePref,added.id);form.reset();remoteReader=null;await route();await browserSources(added.id);$('#copiesStatus').textContent='已添加非官方订阅'}catch(e){$('#copiesStatus').textContent=e.message}
    })();return}
    mutate('正在添加来源…',async()=>{
      const result=await api('libraries','POST',input);
      form.reset();
      clearResults();
      $('#search').value='';resetShelfFilters();
      rememberPref(privateSourcePref,result.id);
      await loadSources(undefined,result.id);
      await api(resource(result.id)+'/catalog','POST');
    });
  };
  $('#clearCatalog').onclick=()=>mutate('正在清理…',async()=>{
    await api('libraries/catalogs','DELETE');
    await loadSources();
    await drawCatalog();
  },'已清理目录缓存');
  $('#removeSource').onclick=()=>{if(browserMode){(async()=>{try{await (await browserApi()).removeSubscription(privatePicker.value);remoteReader=null;await route();await browserSources();$('#copiesStatus').textContent='已移除订阅'}catch(e){$('#copiesStatus').textContent=e.message}})();return;}return mutate('正在移除…',async()=>{
    await api(resource(privatePicker.value),'DELETE');
    clearResults();page=0;
    $('#search').value='';resetShelfFilters();
    await loadSources();
    await drawCatalog();
  },'来源已移除，已有副本可在私人书架阅读');};
})();
