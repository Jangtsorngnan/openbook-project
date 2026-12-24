(() => {
  const dialog = $('#sourcesDialog');
  const originalParent = dialog.parentNode;
  let inline = false;
  const picker = $('#sourcePicker');
  const status = $('#sourcesStatus');
  const results = $('#catalogBooks');
  const labels = {official:'官方', community:'社区', custom:'自定义'};
  let sources = [], copies = [], page = 0, generation = 0, searchTimer;
  let busy = false, showCopies = false;
  const resource = (id=picker.value) => 'libraries/'+encodeURIComponent(id);
  const bytesLabel = bytes => bytes >= 1048576 ? (bytes/1048576).toFixed(1)+' MB' : Math.ceil(bytes/1024)+' KB';

  function button(text, action, name) {
    const control = el('button',text);
    control.type = 'button';
    if(name) control.setAttribute('aria-label', name);
    control.onclick = action;
    return control;
  }

  function setTab(copiesTab) {
    showCopies = copiesTab;
    $('#browseSources').setAttribute('aria-pressed', String(!copiesTab));
    $('#manageCopies').setAttribute('aria-pressed', String(copiesTab));
    $('#sourceBrowse').hidden = copiesTab;
    $('#sourceCopies').hidden = !copiesTab;
  }

  function drawCopies() {
    const list = $('#downloadedBooks');
    list.replaceChildren();
    for(const copy of copies) {
      const row = el('li'), meta = el('div');
      meta.append(el('strong',copy.title), el('small',copy.source_name+' · '+bytesLabel(copy.bytes)));
      const actions = el('div',null,'options');
      if(copy.available) actions.append(button('阅读',()=>read(copy.id),copy.title+' · 阅读'));
      actions.append(button('移除副本',()=>mutate('正在移除…',async()=>{
        await api('libraries/copies/'+encodeURIComponent(copy.id),'DELETE');
        await route();
        await loadSources();
        drawCopies();
      },'已移除下载副本'),copy.title+' · 移除副本'));
      row.append(meta,actions);list.append(row);
    }
    if(!copies.length) list.append(el('li','暂无下载副本'));
  }

  async function loadSources(preferred=picker.value) {
    const data = await api('libraries');
    sources = data.sources;
    copies = data.copies;
    picker.replaceChildren();
    for(const source of sources) {
      const option = el('option',labels[source.kind]+' · '+source.name);
      option.value = source.id;picker.append(option);
    }
    if(sources.some(source=>source.id===preferred)) picker.value = preferred;
    updateSelection();
  }

  function updateSelection() {
    const selected = sources.find(source=>source.id===picker.value);
    $('#sourceAddress').textContent = selected?.url || '';
    picker.disabled = !selected;
    $('#sourceSearch').disabled = !selected;
    $('#refreshCatalog').disabled = !selected;

    $('#removeSource').disabled = !selected || selected.removable===false;
  }

  function read(id) {
    if(dialog.open) dialog.close();
    shelf = 'local';
    const book = library.find(book=>book.id===id);
    if(book) location.hash = url(id,pref('obl.chapter.'+id)||book.start);
  }

  async function drawCatalog() {
    const current = ++generation;
    const source = picker.value;
    if(!source) {
      $('#catalogPages').hidden = true;
      results.replaceChildren(el('li','在「管理来源」添加一个公开书库'));
      return;
    }
    const params = new URLSearchParams({q:$('#sourceSearch').value,page});
    try {
      const data = await api(resource(source)+'/catalog?'+params);
      if(current!==generation) return;
      results.replaceChildren();
      if(!data.cached) results.append(el('li','点击「刷新目录」获取书目'));
      else if(!data.books.length) results.append(el('li','没有符合条件的图书'));
      for(const book of data.books) {
        const row = el('li'), meta = el('div');
        const condensed = BookLanguages.cardText(book,2);
        meta.append(el('strong',book.title),el('small',[book.author,condensed.text].filter(Boolean).join(' · ')));
        if(condensed.extra) {
          const all = el('details',null,'source-languages');
          all.append(el('summary','更多语言'),el('small',condensed.full));
          meta.append(all);
        }
        const actions = el('div',null,'options');
        if(book.downloaded) actions.append(button('阅读',()=>read(book.id), book.title+' · 阅读'));
        if(!book.downloaded||book.update) {
          const action = book.update?'更新':'下载';
          const download = button(action+' · '+bytesLabel(book.bytes),()=>mutate('正在'+action+'《'+book.title+'》…',async()=>{
            await api(resource(source)+'/books/'+encodeURIComponent(book.book_id),'POST',{revision:book.revision});
            await route();
            await loadSources(source);
            await drawCatalog();
          },'《'+book.title+'》已保存到本机'),book.title+' · '+action);
          download.disabled = !book.available;
          actions.append(download);
          if(!book.available) actions.append(el('small','超过单书体积上限'));
        }
        row.append(meta,actions);results.append(row);
      }
      const pages = Math.ceil(data.total/(data.page_size||1));
      $('#catalogPages').hidden = pages<=1;
      $('#previousCatalogPage').disabled = page===0;
      $('#nextCatalogPage').disabled = page+1>=pages;
      $('#catalogPage').textContent = (page+1)+' / '+pages;
    }catch(error) {
      if(current===generation) {results.replaceChildren(el('li','目录暂不可用'));$('#catalogPages').hidden=true;status.textContent = error.message;}
    }
  }

  async function mutate(pending, action, success) {
    if(busy) return;
    busy = true;
    const body = $('.sources-body');
    for(const element of body.querySelectorAll('button,input,select')) {
      if(!element.disabled) {
        element.dataset.libraryBusy='1';
        element.disabled=true;
      }
    }
    dialog.setAttribute('aria-busy','true');
    status.textContent = pending;
    try {
      await action();
      status.textContent = success;
    }catch(error) {
      status.textContent = error.message;
    }finally {
      busy = false;
      for(const element of body.querySelectorAll('[data-library-busy]')) {
        element.disabled=false;
        delete element.dataset.libraryBusy;
      }
      updateSelection();
      dialog.removeAttribute('aria-busy');
    }
  }

  async function readCatalog() {
    updateSelection();
    page=0;
    $('#sourceSearch').value='';
    status.textContent='';
    const selected=sources.find(source=>source.id===picker.value);
    // Never display another source's results while the selection changes.
    ++generation;results.replaceChildren();$('#catalogPages').hidden=true;
    if(selected&&!selected.cached) {
      $('#catalogPages').hidden=true;
      await refresh();
    }else {
      await drawCatalog();
      if(selected?.cached&&!status.textContent)status.textContent='已缓存目录 · 可刷新获取最新书目';
    }
  }

  async function refresh() {
    const source=picker.value;
    if(!source) return;
    await mutate('正在获取目录…',async()=>{
      await api(resource(source)+'/catalog','POST');
      page=0;
      await loadSources(source);
      await drawCatalog();
    },'目录已更新');
  }

  async function open(copiesTab=false, asShelf=false) {
    if(dialog.open&&inline!==asShelf)dialog.close();
    inline=asShelf;
    dialog.classList.toggle('inline-catalog',inline);
    if(inline)$('#publicCatalog').append(dialog);
    else if(dialog.parentNode!==originalParent)originalParent.append(dialog);
    setTab(copiesTab);
    if(!dialog.open){if(inline)dialog.show();else dialog.showModal();}
    status.textContent='';
    try {
      await loadSources();
      if(showCopies) drawCopies();
      else await readCatalog();
    }catch(error) {status.textContent=error.message}
  }
  window.openLibrarySources=open;
  window.showLibraryCatalog=()=>{if(!inline||!dialog.open)open(false,true)};
  window.hideLibraryCatalog=()=>{if(inline){if(dialog.open)dialog.close();inline=false;dialog.classList.remove('inline-catalog');originalParent.append(dialog)}};
  $('#sourcesButton').onclick=()=>{if(libraryDownloadEnabled)open(true)};
  $('#closeSources').onclick=()=>dialog.close();
  $('#browseSources').onclick=()=>{setTab(false);readCatalog()};
  $('#manageCopies').onclick=()=>{setTab(true);status.textContent='';drawCopies()};
  picker.onchange=readCatalog;
  $('#refreshCatalog').onclick=refresh;
  $('#sourceSearch').oninput=()=>{
    page=0;clearTimeout(searchTimer);searchTimer=setTimeout(drawCatalog,160);
  };
  $('#previousCatalogPage').onclick=()=>{page--;drawCatalog()};
  $('#nextCatalogPage').onclick=()=>{page++;drawCatalog()};
  $('#addSource').onsubmit=event=>{
    event.preventDefault();
    const form=event.currentTarget;
    const input=Object.fromEntries(new FormData(form));
    mutate('正在添加来源…',async()=>{
      const result=await api('libraries','POST',input);
      form.reset();
      await loadSources(result.id);
      page=0;
      await drawCatalog();
    },'来源已添加，可刷新目录');
  };
  $('#clearCatalog').onclick=()=>mutate('正在清理…',async()=>{
    await api('libraries/catalogs','DELETE');
    await loadSources();
    await drawCatalog();
  },'已清理目录缓存');
  $('#removeSource').onclick=()=>mutate('正在移除…',async()=>{
    await api(resource(),'DELETE');
    await loadSources();
    page=0;
    await drawCatalog();
  },'来源已移除，可在「已下载」管理已有副本');
})();
