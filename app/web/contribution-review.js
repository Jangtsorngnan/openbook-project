'use strict';

const ContributionReview = (() => {
  const element = (tag, text) => {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const button = (text, act) => {
    const node = element('button', text);
    node.type = 'button';
    node.onclick = act;
    return node;
  };
  const format = /^open-book-library\/revisions\/[12]$/;
  let dialog;

  function open({book, edition, chapter, isCurrent, request}) {
    dialog?.remove();
    const d = dialog = element('dialog');
    d.id = 'contribution-dialog';
    d.setAttribute('aria-labelledby','contribution-title');
    const heading = element('h2','核对改稿 · '+chapter);
    heading.id = 'contribution-title';
    const controls = element('div');
    controls.className = 'dlg-head';
    controls.append(heading,button('关闭',()=>d.close()));
    const body = element('div');
    body.className = 'dlg-body';
    const picker = element('input');
    picker.type='file';
    picker.accept='.json,application/json';
    picker.setAttribute('aria-label','选择改稿包');
    const status = element('p','一次只合入本章选中的文字。插图改动和其他章节可用全包预检命令单独核对。');
    status.setAttribute('aria-live','polite');
    const list = element('div');
    list.className='contribution-list';
    const apply = button('合入选中段落', applySelected);
    apply.disabled = true;
    const checkpoint = 'obl.contribution.undo.'+JSON.stringify([book,edition,chapter]);
    let handle = '';
    try{handle=localStorage.getItem(checkpoint)||''}catch{}
    const undo = button('撤销上次合入', undoSelected);
    undo.hidden = !handle;
    const actions=element('div');
    actions.className='contribution-actions';
    actions.append(apply,undo);
    body.append(picker,status,list,actions);
    d.append(controls,body);
    document.querySelector('#reader').append(d);
    d.showModal();

    const path = 'book/'+encodeURIComponent(book)+'/chapter/'+encodeURIComponent(chapter);
    const ready = () => d.open && isCurrent();
    let ticket = 0, pending = false, selected = [];
    const updateButtons = () => {
      apply.disabled = pending || !selected.some(({check})=>check.checked);
      undo.disabled = pending;
      picker.disabled = pending;
    };
    const forget = () => {
      handle='';
      try{localStorage.removeItem(checkpoint)}catch{}
      undo.hidden=true;
    };
    const quote = (label,value) => element('p',label+'：'+(value || '（空）'));

    picker.onchange = async () => {
      const file = picker.files[0], id=++ticket;
      selected=[];list.replaceChildren();updateButtons();
      if(!file)return;
      status.textContent='正在按章号和段号核对…';
      try{
        if(file.size>16*1024*1024)throw Error('改稿包超过 16 MiB');
        const p = JSON.parse(await file.text());
        if(!format.test(p?.format)||p?.book?.id!==book||p?.book?.edition!==edition){
          throw Error('改稿包格式、书号或底本版次不匹配');
        }
        if(!Array.isArray(p.changes)||p.changes.length>10000)throw Error('改稿条目无效');
        const edits=p.changes.filter(item=>item?.chapter===chapter);
        if(edits.length>500)throw Error('本章条目超过 500，请先拆分核对');
        const rows=await request(path);
        if(id!==ticket||!ready())return;
        const indexed=new Map(rows.map(row=>[row.id,row]));
        const seen=new Set();
        const fragment=document.createDocumentFragment();
        for(const patch of edits){
          if(typeof patch?.id!=='string'||typeof patch.previous!=='string'||typeof patch.text!=='string'
              ||seen.has(patch.id))throw Error('段号重复或文字条目无效');
          seen.add(patch.id);
          const row=indexed.get(patch.id);
          const current=row?.translated||'';
          const line=element('section');
          const check=element('input');
          const label=element('label');
          let reason='';
          if(!row||['figure','gap'].includes(row.kind))reason='段落不存在或不可编辑';
          else if(current===patch.text)reason='相同，无需合入';
          else if(current!==patch.previous)reason='底本已变化，需人工核对';
          check.type='checkbox';
          check.disabled=!!reason;
          check.onchange=updateButtons;
          label.append(check,element('strong',patch.id+(reason?' · '+reason:'')));
          line.append(label,quote('导出时底本',patch.previous),quote('当前站内',current),quote('拟合入',patch.text));
          fragment.append(line);
          if(!reason)selected.push({check,patch:{id:patch.id,previous:patch.previous,text:patch.text}});
        }
        list.replaceChildren(fragment);
        const imageStatus=p.format.endsWith('/1')?'旧版改稿包仅含文字':
          p.imagesUnavailable===true?'导出时未能读取插图改动，仅含文字':
          '插图改动 '+(Array.isArray(p.images)?p.images.length:0)+' 项';
        status.textContent='本章 '+edits.length+' 项，其他章 '+(p.changes.length-edits.length)
          +' 项，'+imageStatus+'。仅勾选需要合入的本章文字。';
        updateButtons();
      }catch(err){
        if(id!==ticket||!ready())return;
        selected=[];list.replaceChildren();updateButtons();
        status.textContent=err.message||'无法读取改稿包';
      }
    };

    async function applySelected(){
      if(!ready()||pending)return;
      const patches=selected.filter(({check})=>check.checked).map(({patch})=>patch);
      if(!patches.length)return;
      if(patches.length>50){status.textContent='单次最多合入 50 段';return;}
      pending=true;updateButtons();
      try{
        const result=await request(path+'/contributions','PATCH',{edition,selected:patches});
        handle=result.transaction;
        try{localStorage.setItem(checkpoint,handle)}catch{}
        status.textContent='已合入 '+patches.length+' 段。可撤销本次合入；重新打开本章可读到站内新译文。';
        undo.hidden=false;
        selected=[];list.replaceChildren();picker.value='';
      }catch(err){status.textContent=err.message||'合入结果未确认，请重新打开本章核对'}
      finally{pending=false;updateButtons()}
    }
    async function undoSelected(){
      if(!ready()||pending||!handle||!confirm('撤销上次合入？如果本章此后又被修改，将拒绝自动撤销。'))return;
      pending=true;updateButtons();
      try{
        await request(path+'/contributions/undo','PATCH',{edition,transaction:handle});
        forget();selected=[];list.replaceChildren();picker.value='';
        status.textContent='已撤销。重新打开本章可读到之前的译文。';
      }catch(err){status.textContent=err.message||'无法撤销'}
      finally{pending=false;updateButtons()}
    }
  }
  return {open};
})();
