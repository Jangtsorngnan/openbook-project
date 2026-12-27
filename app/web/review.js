// Only loaded by an explicit visit to the opt-in site review desk.
const labels={requested:'待授权',authorized:'可交稿',pending:'待审核',prepared:'已导出候选稿',withdrawn:'已撤回',closed:'已结束'};
const describe=s=>[s.book,s.edition,s.chapter].join(' · ');
const time=t=>new Date(t*1000).toLocaleString();
function node(tag,text,cls){
  const n=document.createElement(tag);
  if(text!=null)n.textContent=text;
  if(cls)n.className=cls;
  return n;
}
function row(...children){
  const n=node('div',null,'review-row');n.append(...children);return n;
}
function input(label,type='text'){
  const n=node('input');n.type=type;n.autocomplete='off';
  n.placeholder=label;n.setAttribute('aria-label',label);return n;
}
function labeled(label,n){
  const wrap=node('label');wrap.append(n,label);return wrap;
}
function saveJSON(data){
  const a=node('a');a.href=URL.createObjectURL(new Blob([JSON.stringify(data,null,2)],{type:'application/json'}));
  a.download='review-'+data.book.id+'.json';a.click();setTimeout(()=>URL.revokeObjectURL(a.href),15000);
}
async function call(action,data={},token){
  const headers={'Content-Type':'application/json','X-OBL':'1'};
  if(token)headers.Authorization='Bearer '+token;
  const resp=await fetch('/api/review/'+action,{method:'POST',headers,body:JSON.stringify(data),cache:'no-store',redirect:'error'});
  const result=await resp.json().catch(()=>({}));
  if(!resp.ok)throw Error(result.detail||'请求失败，请检查格式与大小');
  return result;
}

export function openReview({admin,books,ai}){
  const dialog=node('dialog');dialog.id='reviewDesk';
  const title=node('strong',admin?'审核投稿':'参与校订');
  dialog.setAttribute('aria-label',title.textContent);
  const close=node('button','关闭'),body=node('div'),notice=node('div');
  notice.setAttribute('role','status');
  const head=row(title,close);head.classList.add('review-head');
  dialog.append(head,notice,body);document.body.append(dialog);
  close.onclick=()=>dialog.close();
  dialog.onclose=()=>dialog.remove();
  dialog.showModal();
  let busy=false;
  async function act(fn){
    if(busy||!dialog.open)return;
    busy=true;body.inert=true;notice.textContent='处理中…';
    try{await fn();if(notice.textContent==='处理中…')notice.textContent=''}
    catch(e){notice.textContent=e.message}
    finally{busy=false;body.inert=false}
  }
  function button(label,fn,primary=false){
    const b=node('button',label,primary?'ok':'');b.onclick=()=>act(fn);return b;
  }
  function show(...nodes){body.replaceChildren(...nodes);dialog.scrollTop=0}
  const hint=text=>node('p',text,'review-hint');
  const name=s=>books.find(b=>b.id===s.book)?.title||s.book;
  async function visitor(){
    const receipt=input('粘贴私密回执','password');
    const check=button('查进度',()=>progress(receipt.value.trim()));
    show(node('h3','已有申请'),row(receipt,check));
    if(!books.length){body.append(hint('本站暂无开放校订的书目。'));return}
    const book=node('select'), chapter=node('select'), note=node('textarea');
    book.setAttribute('aria-label','站内书目');chapter.setAttribute('aria-label','章节');
    for(const b of books)book.add(new Option(b.title+' · '+b.edition,b.id));
    note.placeholder='说明校订范围及授权依据，请勿填写私人资料';note.rows=2;
    async function chapters(){
      chapter.replaceChildren();
      const meta=await serverApi('book/'+encodeURIComponent(book.value));
      for(const ch of meta.toc)chapter.add(new Option(ch.id+' · '+ch.title,ch.id));
    }
    book.onchange=()=>act(chapters);
    const submit=button('申请校订',async()=>{
      if(!note.value.trim()||!chapter.value)throw Error('请选择章节并说明校订范围');
      const result=await call('apply',{book:book.value,edition:books.find(b=>b.id===book.value).edition,chapter:chapter.value,note:note.value});
      const key=input('私密回执');key.readOnly=true;key.value=result.receipt;
      show(node('h3','已申请，请保存私密回执'),hint('凭此回执查进度、交稿或撤回。关闭后不再显示，请勿公开。'),key,
        row(button('复制回执',async()=>{key.select();await navigator.clipboard.writeText(key.value);notice.textContent='已复制'}),
          button('查看进度',()=>progress(key.value))));
    },true);
    body.append(node('h3','提交单章文字校订'),hint('先申请范围。获准后用工作台「导出修改」的 JSON 交稿，最多 50 段。'),book,chapter,note,submit);
    await chapters();
  }
  async function progress(token){
    if(!token)throw Error('请输入私密回执');
    const s=await call('status',{},token);
    show(row(button('返回',visitor),node('strong',labels[s.status]),button('刷新',()=>progress(token))),
      node('h3',name(s)),hint(describe(s)));
    if(s.feedback)body.append(node('p',s.feedback));
    if(s.status==='authorized'){
      const file=input('选择单章改稿','file');file.accept='.json';
      const rights=input('投稿授权','checkbox'),consent=input('允许模型处理','checkbox'),preview=node('div');
      let bundle;
      file.onchange=()=>act(async()=>{
        bundle=null;preview.replaceChildren();
        const f=file.files[0];
        if(!f||f.size>500*1024)throw Error('请选择 500 KiB 以内的改稿 JSON');
        const b=JSON.parse(await f.text());
        if(b.book?.id!==s.book||b.book?.edition!==s.edition||b.images?.length||b.imagesUnavailable||
          !Array.isArray(b.changes)||!b.changes.length||b.changes.length>50||b.changes.some(c=>c.chapter!==s.chapter))
          throw Error('请核对书号、版次及授权章节，仅支持单章纯文字');
        for(const c of b.changes)preview.append(node('strong',c.id),hint(c.previous),node('p',c.text));
        bundle={format:b.format,book:{id:s.book,edition:s.edition},changes:b.changes.map(({chapter,id,previous,text})=>({chapter,id,previous,text}))};
      });
      if(s.expires*1000<=Date.now())body.append(hint('已过期，请联系维护者重新授权。'));
      else body.append(hint('一次交稿，有效至 '+time(s.expires)),file,preview,
        labeled('我有权分享所选改动，同意审核后通过 Git 公开入选文字',rights),
        labeled('允许审核方将所选段落及对应底本交给外部 Agent 或模型校对（可选）',consent),
        button('私密交稿',async()=>{
          if(!bundle||!rights.checked)throw Error('请选择文件并确认投稿权利');
          await call('upload',{version:s.version,bundle,rights:true,consent:consent.checked},token);
          await progress(token);
        },true));
    }
    if(s.status==='prepared')body.append(hint('维护者已导出候选稿。Git 合并后才会发布。'));
    if(!['withdrawn','closed'].includes(s.status))body.append(button('撤回申请',async()=>{
      if(!confirm('清除站内稿件？已导出或发布的副本需另联系维护者处理。'))return;
      await call('withdraw',{version:s.version},token);await progress(token);
    }));
  }
  async function queue(){
    const {items}=await call('list');
    show(row(node('strong','投稿队列 · '+items.length),button('刷新',queue)));
    if(!items.length)body.append(hint('还没有投稿申请。'));
    for(const s of items){
      const b=button(name(s),()=>inspect(s.id));b.className='review-open';
      b.append(hint(describe(s)+' · '+s.id.slice(0,8)));
      body.append(row(b,node('span',labels[s.status])));
    }
  }
  async function inspect(id){
    const s=await call('inspect',{id}),version=s.version;
    const update=async(action,args={})=>{await call(action,{id,version,...args});await inspect(id)};
    show(row(button('‹ 投稿队列',queue),node('strong',labels[s.status])),node('h3',name(s)),hint(describe(s)),node('p',s.note));
    if(s.feedback)body.append(hint(s.feedback));
    if(s.status==='authorized')body.append(hint('授权至 '+time(s.expires)));
    if(['requested','authorized'].includes(s.status))body.append(button('授权单次交稿',()=>update('authorize'),true));
    if(s.stale)body.append(hint('底本已变化。请退修后重新核对。'));
    const choices=[];
    for(const [i,c] of s.changes.entries()){
      const part=node('section'),pick=input(c.id,'checkbox');
      pick.disabled=s.stale||s.status!=='pending';
      choices.push({pick,c});
      part.append(labeled(c.id,pick),hint('原文 · '+(s.originals?.[i]?.original||'—')),hint('底本 · '+c.previous),node('p','投稿 · '+c.text));
      body.append(part);
    }
    if(!s.stale&&s.status==='pending')body.append(button('导出选中改稿',async()=>{
      const selected=choices.filter(x=>x.pick.checked).map(x=>x.c.id);
      if(!selected.length)throw Error('请先选中段落');
      if(!confirm(describe(s)+'\n已核对权利和差异，导出 '+selected.join('、')+' 供 Git 审核？不会直接发布。'))return;
      saveJSON(await call('prepare',{id,version,selected,confirm:true}));await inspect(id);
    },true));
    if(s.status==='prepared')body.append(hint('仅已导出。请用 prepare_revision_pr.py 核对 Git 书号、提交及清单，提交 PR 前再次核查撤回状态。'));
    if(!['withdrawn','closed'].includes(s.status)){
      const feedback=input('给投稿人的说明');
      const send=action=>async()=>{
        if(!feedback.value.trim())throw Error('请填写说明');
        if(confirm((action==='return'?'退修并重新授权':'结束处理')+'，将清除暂存稿。投稿人将看到以下说明：\n'+feedback.value))await update(action,{feedback:feedback.value});
      };
      const line=row(feedback);
      if(s.status==='pending')line.append(button('退修',send('return')));
      line.append(button('结束',send('close')));body.append(line);
    }
    const log=node('details');log.append(node('summary','处理记录'));
    for(const e of s.events)log.append(hint([time(e.at),e.actor,e.action,e.hash].join(' · ')));
    body.append(log);
  }
  act(admin?queue:visitor);
}
