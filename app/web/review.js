// Only loaded by an explicit visit to the opt-in site review desk.
const labels={requested:'待授权',authorized:'可交稿',pending:'待审核',prepared:'已导出候选稿',withdrawn:'已撤回',closed:'已结束'};
const describe=s=>[s.book,s.edition,s.chapter].join(' · ');
const time=t=>new Date(t*1000).toLocaleString();
const recipientName=r=>r.mode==='byok'?r.label+' · '+r.endpoint+' · '+r.model:r.label+' · 外部 Agent';
const recipientKey=r=>JSON.stringify([r.id,r.label,r.mode,r.endpoint??null,r.model??null]);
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
function saveJSON(data,filename='review-'+data.book.id+'.json'){
  const a=node('a');a.href=URL.createObjectURL(new Blob([JSON.stringify(data,null,2)],{type:'application/json'}));
  a.download=filename;a.click();setTimeout(()=>URL.revokeObjectURL(a.href),15000);
}
async function call(action,data={},token){
  const headers={'Content-Type':'application/json','X-OBL':'1'};
  if(token)headers.Authorization='Bearer '+token;
  const resp=await fetch('/api/review/'+action,{method:'POST',headers,body:JSON.stringify(data),cache:'no-store',redirect:'error'});
  const result=await resp.json().catch(()=>({}));
  if(!resp.ok)throw Error(result.detail||'请求失败，请检查格式与大小');
  return result;
}

export function openReview({books,serverApi,ai,current,page,view,contribution}){
  const admin=!!page;
  const dialog=page||node('dialog');
  const body=node('div'),notice=node('div');
  notice.setAttribute('role','status');
  if(page){
    window.addEventListener('pagehide',()=>page.dispatchEvent(new Event('close')),{once:true});
  }else{
    if(document.querySelector('#reviewDesk[open]'))return;
    dialog.id='reviewDesk';
    dialog.setAttribute('aria-label','参与');
    const close=node('button','关闭'),head=row(node('strong','参与'),close);
    head.classList.add('review-head');
    dialog.append(head);
    document.body.append(dialog);
    close.onclick=()=>dialog.close();
    dialog.onclose=()=>dialog.remove();
    dialog.showModal();
  }
  const tabs=node('nav',null,'participate');
  if(!admin)dialog.append(tabs);
  dialog.append(notice,body);
  let live=true;
  dialog.addEventListener('close',()=>{live=false},{once:true});
  let busy=false;
  async function act(fn){
    if(busy||!live)return;
    busy=true;body.inert=true;tabs.inert=true;notice.textContent='处理中…';
    try{await fn();if(notice.textContent==='处理中…')notice.textContent=''}
    catch(e){notice.textContent=e.message}
    finally{busy=false;body.inert=false;tabs.inert=false}
  }
  function button(label,fn,primary=false){
    const b=node('button',label,primary?'ok':'');b.onclick=()=>act(fn);return b;
  }
  function show(...nodes){body.replaceChildren(...nodes);if(page)window.scrollTo(0,0);else dialog.scrollTop=0}
  const hint=text=>node('p',text,'review-hint');
  const name=s=>books.find(b=>b.id===s.book)?.title||s.book;
  const eligible=s=>s.status==='pending'&&s.recipient&&!s.has_draft&&(s.recipient.mode!=='byok'||ai);
  let history=view==='history',offset=0;
  const pageSize=50;
  function issues(){
    const a=node('a','求书 · 认领 · 推荐书库');
    a.href='https://github.com/Jangtsorngnan/openbook-public-library/issues';
    a.target='_blank';a.rel='noopener noreferrer';a.className='review-hint';
    return a;
  }
  const statusNames={open:'待认领',claimed:'已认领',submitted:'待审核',closed:'已结束'};
  function receiptView(value,title){
    const key=input('私密回执');key.readOnly=true;key.value=value;
    show(node('h3',title),hint('保存回执后，可凭它查进度或交稿。'),key,
      row(button('复制回执',async()=>{key.select();await navigator.clipboard.writeText(key.value);notice.textContent='已复制'}),
      button('查看进度',()=>progress(value))));
  }
  async function requests(){
    showRequests((await call('requests')).items);
  }
  // The initial list is read-only. A slow response must neither block the
  // other tabs nor replace a form the visitor has already opened.
  async function browseRequests(){
    const pending=hint('正在读取…');
    show(pending);
    try{
      const {items}=await call('requests');
      if(live&&body.contains(pending))showRequests(items);
    }catch(e){if(live&&body.contains(pending))pending.textContent=e.message}
  }
  function showRequests(items){
    show();
    if(admin)body.append(row(node('h1','求书与认领'),button('刷新',requests)));
    else{
      const title=input('书名'),scope=input('目标语言、版本或章节');
      title.maxLength=80;scope.maxLength=60;
      body.append(hint('书名和需求将公开，请勿填写个人信息。'),title,scope,button('发布求书',async()=>{
        const result=await call('request_new',{title:title.value,scope:scope.value});
        if(result.duplicate){
          await requests();notice.textContent='已有相同请求 · '+statusNames[result.item.status];return;
        }
        receiptView(result.receipt,'已发布求书');
      },true));
    }
    if(!items.length)body.append(hint('暂无求书'));
    for(const item of items){
      const {id,version}=item;
      const info=node('div');info.append(node('strong',item.title),hint(item.scope));
      const line=row(info,hint(statusNames[item.status]));
      if(item.status==='open'&&!admin)line.append(button('认领',async()=>{
        if(!confirm('认领《'+item.title+'》 · '+item.scope+'？'))return;
        const result=await call('request_claim',{id,version});
        receiptView(result.receipt,'已认领 · '+item.title);
      }));
      if(admin){
        if(item.proposal)info.append(node('p',item.proposal));
        if(item.status==='claimed')line.append(button('释放认领',async()=>{
          if(confirm('恢复为待认领？')){await call('request_release',{id,version});await requests()}
        }));
        line.append(button('结束',async()=>{
          if(confirm('结束这条求书？此操作不会发布书稿。')){await call('request_close',{id,version});await requests()}
        }));
      }
      body.append(line);
    }
    if(!admin)body.append(issues());
  }
  async function requestProgress(token){
    const {item,owner}=await call('request_status',{},token);
    const {id,version}=item;
    show(row(node('strong',item.title),hint(statusNames[item.status])),node('p',item.scope),button('刷新',()=>requestProgress(token)));
    if(!owner&&item.status==='claimed'){
      const link=input('公开仓库或合并请求链接','url');
      body.append(link,row(button('放弃认领',async()=>{
        if(confirm('放弃后原回执将失效。')){await call('request_release',{id,version},token);await requests()}
      }),button('提交审核',async()=>{
        await call('request_submit',{id,version,proposal:link.value},token);await requestProgress(token);
      },true)));
    }
  }
  function track(){
    const receipt=input('粘贴私密回执','password');
    show(row(receipt,button('查进度',()=>progress(receipt.value.trim()),true)));
  }
  const kinds={source:'书稿链接',book:'书籍包',revision:'我的版本',feedback:'反馈'};
  const states={...labels,handled:'已处理',revise:'请修改后重投',declined:'未采纳'};
  function choice(label,options){
    const sel=node('select');sel.setAttribute('aria-label',label);
    for(const [key,text] of options)sel.add(new Option(text,key));
    return sel;
  }
  async function send(data){
    if(new Blob([JSON.stringify(data)]).size>16*1024*1024)throw Error('书稿过大，请改用链接投稿');
    const {receipt}=await call('intake_submit',data);
    receiptView(receipt,'已提交 · '+data.title);
  }
  function compose(feedback=false){
    const ctx=contribution;
    const modes=[['source','提交链接'],['book','上传书籍包']];
    if(ctx)modes.unshift(['revision','提交我的版本']);
    const type=choice('投稿方式',modes);
    if(ctx?.kind!=='revision')type.value='source';
    const title=input(feedback?'书名或主题':'书名'),link=input('GitHub、Gitee 或 HTTP(S) 地址','url');
    const note=node('textarea'),rights=input('确认投稿权利','checkbox');
    note.placeholder=feedback?'哪里需要改进？':'说明（可选）';note.rows=3;
    const file=input('书籍包','file');file.accept='.zip,.json';
    const scope=choice('提交范围',[['full','完整译本'],['changes','只交改动'],['some','选择章节']]);
    const chapters=node('div',null,'chapter-picks');
    const fields=node('div',null,'intake-fields');
    const pos=ctx?.position||'';
    const repo=ctx?.issue?.replace(/\/issues\/new$/,'');
    if(feedback&&ctx){title.value=ctx.title;title.readOnly=true}
    const submit=button(feedback?'匿名反馈':'匿名投稿',async()=>{
      const kind=feedback?'feedback':type.value;
      const data={kind,title:title.value.trim()};
      if(!data.title)throw Error('请填写'+title.placeholder);
      if(!feedback&&!rights.checked)throw Error('请确认有权提交这份书稿');
      if(!feedback)data.rights=true;
      if(feedback&&!note.value.trim())throw Error('请填写反馈内容');
      const text=[feedback&&pos,note.value.trim()].filter(Boolean).join('\n');
      if(text)data.note=text;
      if(kind==='source'){
        if(!link.value.trim())throw Error('请填写书稿链接');
        data.url=link.value.trim();
      }else if(kind==='book'){
        const blob=file.files[0];
        if(!blob||blob.size>10*1024*1024)throw Error('请选择 10 MB 以内的 JSON 或 ZIP 文件');
        data.file=await new Promise((resolve,reject)=>{
          const r=new FileReader();r.onload=()=>resolve(r.result.split(',')[1]);r.onerror=()=>reject(Error('无法读取文件'));r.readAsDataURL(blob);
        });
      }else if(kind==='revision'){
        const selected=scope.value==='some'?new Set([...chapters.querySelectorAll(':checked')].map(i=>i.value)):null;
        if(selected&&!selected.size)throw Error('请选择要提交的章节');
        const p=await ctx.build(scope.value,selected);
        const desc=p.chapters?p.chapters.length+' 章译文':p.changes.length+' 处文字改动（含改前内容）';
        if(!live||!confirm('提交《'+data.title+'》'+p.target+' · '+desc+'、'+p.images.length+' 处插图改动供本站审核？'))return;
        data.payload=p;
      }
      if(repo&&(feedback||kind==='revision'))data.url=repo;
      if(live)await send(data);
    },true);
    function render(){
      const rev=type.value==='revision';
      title.readOnly=rev;title.value=rev?ctx.title:'';
      fields.replaceChildren();
      if(rev){
        fields.append(scope,chapters);
        if(repo)fields.append(hint('来源 · '+repo));
        scope.onchange=()=>{
          chapters.hidden=scope.value!=='some';
          if(!chapters.hidden&&!chapters.childElementCount)for(const [id,name] of ctx.chapters){
            const box=input(name,'checkbox');box.value=id;chapters.append(labeled(name,box));
          }
        };
        scope.onchange();
      }else if(type.value==='source')fields.append(link);
      else fields.append(file,hint('JSON / ZIP · 最大 10 MB'));
    }
    if(feedback){
      show(title);
      if(ctx){
        body.append(hint(pos));
        if(ctx.quote)note.value='「'+ctx.quote+'」\n';
        if(ctx.issue){
          body.append(hint('来源 · '+repo));
          const a=node('a','去来源仓库提 Issue ↗');a.href=ctx.issue;a.target='_blank';a.rel='noopener noreferrer';
          a.onclick=()=>{a.href=ctx.issue+'?'+new URLSearchParams({title:ctx.title,body:pos+'\n'+note.value.slice(0,400)})};
          body.append(a);
        }
      }
      body.append(note,submit);
    }else{
      show(type,title,fields,note,labeled('我有权提交这份书稿供审核',rights),submit);
      type.onchange=render;render();
      if(books.length){
        const extra=node('details');extra.append(node('summary','其他方式'),button('申请单章校订',visitor));body.append(extra);
      }
    }
  }
  async function intakeProgress(token){
    const item=await call('intake_status',{},token);
    show(row(node('strong',item.title),hint(states[item.status])),node('p',item.reply),button('刷新',()=>intakeProgress(token)));
    if(item.status==='pending')body.append(button('撤回投稿',async()=>{
      if(confirm('撤回后将清除本站收到的内容。')){await call('intake_withdraw',{},token);await intakeProgress(token)}
    }));
  }
  async function inspectIntake(item){
    const {id}=item;
    const {data,status,reply}=await call('intake_detail',{id});
    show(button('‹ 投稿队列',queue),node('h2',item.title),hint(kinds[item.kind]+' · '+states[status]+' · '+time(item.updated)));
    if(reply)body.append(node('p',reply));
    if(data.url)body.append(node('p',data.url));
    if(data.note)body.append(node('p',data.note));
    if(data.rights)body.append(hint('投稿人已确认有权提交'));
    if(data.file)body.append(button('下载书籍包 · '+data.ext,()=>{
      const bytes=Uint8Array.from(atob(data.file),c=>c.charCodeAt(0));
      const a=node('a');a.download=id+'.'+data.ext;a.href=URL.createObjectURL(new Blob([bytes]));a.click();
      setTimeout(()=>URL.revokeObjectURL(a.href),15000);
    }));
    const p=data.payload;
    if(p){
      body.append(button('下载版本',()=>saveJSON(p,id+'.json')));
      if(p.chapters){
        for(const ch of p.chapters){
          const d=node('details');d.append(node('summary',ch.code));
          d.ontoggle=()=>{if(d.open&&d.childElementCount===1)d.append(node('p',Object.values(ch.translations).join('\n\n')))};
          body.append(d);
        }
      }else{
        const preview=node('div');let i=0;
        const more=button('更多改动',next);
        function next(){
          for(const c of p.changes.slice(i,i+30))preview.append(hint(c.chapter+' · '+c.id),node('p',c.previous,'proof-report'),node('p',c.text,'proof-edit'));
          i+=30;more.hidden=i>=p.changes.length;
        }
        next();body.append(preview,more);
      }
      if(p.images?.length)body.append(hint('插图改动 '+p.images.length+' 处，下载后核对'));
    }
    if(status!=='pending')return;
    const answer=node('textarea');answer.placeholder='回复投稿人，可附处理链接';
    const decision=choice('处理结果',[['handled','已处理'],['revise','请修改后重投'],['declined','未采纳']]);
    body.append(answer,row(decision,button('完成处理',async()=>{
      if(!answer.value.trim())throw Error('请填写回复');
      if(!confirm('确认回复并结案？本站将移除投稿正文和附件，请先保存需要的文件。此操作不会发布书稿。'))return;
      await call('intake_decide',{id,status:decision.value,reply:answer.value,confirm:true});await queue();
    },true)));
  }
  const initial=contribution?.kind==='feedback'?2:contribution?1:0;
  const pages=[['求书与认领',browseRequests],['投稿',()=>compose()],['反馈',()=>compose(true)],['查进度',track]];
  if(!admin){
    for(const [title,fn] of pages){
      const tab=button(title,()=>{
        for(const el of tabs.children)el.classList.toggle('active',el===tab);
        fn();
      });
      tabs.append(tab);
    }
    tabs.children[initial].classList.add('active');
  }
  async function visitor(){
    show();
    if(!books.length){body.append(hint('本站暂无开放校订的书目。'),issues());return}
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
    let pendingRequest=null;
    const submit=button('申请校订',async()=>{
      if(!note.value.trim()||!chapter.value)throw Error('请选择章节并说明校订范围');
      const payload={book:book.value,edition:books.find(b=>b.id===book.value).edition,chapter:chapter.value,note:note.value};
      const signature=JSON.stringify(payload);
      if(pendingRequest?.signature!==signature)pendingRequest={signature,key:Array.from(crypto.getRandomValues(new Uint8Array(32)),b=>b.toString(16).padStart(2,'0')).join('')};
      const result=await call('apply',{...payload,request_key:pendingRequest.key});
      pendingRequest=null;
      receiptView(result.receipt,'已申请，请保存私密回执');
    },true);
    body.append(node('h3','提交单章文字校订'),hint('先申请范围。获准后用工作台「导出修改」的 JSON 交稿，最多 50 段。'),book,chapter,note,submit,issues());
    await chapters();
  }
  async function progress(token){
    if(!token)throw Error('请输入私密回执');
    if(token.startsWith('in_'))return intakeProgress(token);
    if(token.startsWith('req_'))return requestProgress(token);
    const s=await call('status',{},token);
    show(row(button('返回',visitor),node('strong',labels[s.status]),button('刷新',()=>progress(token))),
      node('h3',name(s)),hint(describe(s)));
    if(s.feedback)body.append(node('p',s.feedback));
    if(s.status==='pending'||s.status==='prepared')body.append(hint('校对接收方：'+(s.recipient?recipientName(s.recipient):'仅人工审核（不对外发送）')));
    if(s.status==='authorized'){
      const file=input('选择单章改稿','file');file.accept='.json';
      const rights=input('投稿授权','checkbox'),recipient=node('select'),preview=node('div');
      recipient.setAttribute('aria-label','校对接收方');
      recipient.add(new Option('仅人工审核（不对外发送）',''));
      const allowedRecipients=new Map((s.recipients||[]).map(r=>[r.id,r]));
      for(const r of allowedRecipients.values())recipient.add(new Option(recipientName(r),r.id));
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
        ...(allowedRecipients.size?[hint('校对接收方（可选，只提供所选改动及对应底本、原文。外部 Agent 获取内容后，本站无法控制其后续传输。）'),recipient]:[]),
        button('私密交稿',async()=>{
          if(!bundle||!rights.checked)throw Error('请选择文件并确认投稿权利');
          await call('upload',{version:s.version,bundle,rights:true,recipient:allowedRecipients.get(recipient.value)||null},token);
          await progress(token);
        },true));
    }
    if(s.status==='prepared')body.append(hint('维护者已导出候选稿。Git 合并后才会发布。'));
    if(s.status==='closed'&&s.expired)body.append(hint('申请已过期，请重新申请。'));
    if(!['withdrawn','closed'].includes(s.status))body.append(button('撤回申请',async()=>{
      if(!confirm('清除站内稿件？已导出或发布的副本需另联系维护者处理。'))return;
      await call('withdraw',{version:s.version},token);await progress(token);
    }));
  }
  // Queue checkboxes are the selection; no second list or separate provider picker.
  function batch(checks){
    const panel=node('details'),summary=node('summary','委托预审'),controls=node('div');
    panel.append(summary, hint('勾选待审核稿件，同一批须使用同一授权接收方。'),controls);
    const instruction=node('textarea');instruction.rows=2;
    instruction.setAttribute('aria-label','校对任务');
    instruction.value='核查数字、人名、漏译及术语一致性，标出需人工复核的段落。';
    const receiver=hint(''),provider=node('div'),key=input('API Key','password');
    provider.append(key,hint('密钥仅用于本次委托。每稿最多请求一次，输出上限 2048 tokens，费用以服务商为准。'));
    const advanced=node('details'),minutes=input('有效分钟','number');
    minutes.value=15;minutes.min=1;minutes.max=60;
    advanced.append(node('summary','授权时限 · 默认 15 分钟'),labeled('分钟',minutes));
    minutes.oninput=()=>advanced.firstChild.textContent='授权时限 · '+minutes.value+' 分钟';
    let lastProfile;
    const selected=()=>checks.filter(x=>x.check.checked).map(x=>x.s);
    function selectionChanged(){
      const picked=selected(),profile=picked[0]?.recipient;
      const profileKey=profile?recipientKey(profile):undefined;
      if(lastProfile!==profileKey){key.value='';lastProfile=profileKey;}
      for(const {s,check} of checks)check.disabled=!check.checked&&!!profile&&
        (recipientKey(s.recipient)!==profileKey||picked.length>=20);
      summary.textContent='委托预审 · '+(picked.length?'已选 '+picked.length+' 稿':checks.length+' 稿可选');
      controls.hidden=!picked.length;
      provider.hidden=profile?.mode!=='byok';
      receiver.textContent=profile?recipientName(profile):'';
      if(picked.length)panel.open=true;
    }
    for(const {check} of checks)check.onchange=selectionChanged;
    controls.append(receiver,instruction,provider,advanced,
      button('核对并授权',async()=>{
        const picked=selected(),profile=picked[0]?.recipient;
        if(!profile||picked.length>20||picked.some(s=>recipientKey(s.recipient)!==recipientKey(profile))||!instruction.value.trim())
          throw Error('请勾选同一接收方的 1–20 稿并写明任务');
        const items=picked.map(({id,version})=>({id,version}));
        const byok=profile.mode==='byok';
        const llm={base_url:profile.endpoint,model:profile.model,api_key:key.value.trim()};
        if(byok&&!llm.api_key)throw Error('请填写所选接收方的模型密钥');
        if(!minutes.checkValidity()||!+minutes.value)throw Error('请核对时限');
        if(!confirm('将所选文字交给 '+recipientName(profile)+'？\n'+
          picked.map(s=>describe(s)+' · '+s.id.slice(0,8)+' #'+s.version).join('\n')+'\n'+minutes.value+' 分钟内，最多 '+items.length+' 稿次。仅可写建议。'))return;
        const grant=await call('grant',{items,instruction:instruction.value,mode:profile.mode,recipient:profile.id,minutes:+minutes.value,budget:items.length,confirm:true});
        key.value='';
        if(!byok){
          const out=node('textarea');out.readOnly=true;out.rows=7;
          out.value=JSON.stringify({...grant,items},null,2);
          show(node('h3','外部 Agent 授权'),hint('凭证仅显示一次。仅交给投稿人选定的接收方，切勿公开。外部工具获取的内容无法由本站追回。'),out,button('返回队列',queue));return;
        }
        const output=node('div'),stop=node('button','停止并撤销');
        let stopped=false,done=0,failed=0;
        async function cancel(){
          if(stopped)return;
          stopped=true;stop.disabled=true;
          try{await call('revoke',{task:grant.task});stop.textContent='已撤销'}
          catch{stop.textContent='请从队列检查授权'}
        }
        stop.onclick=cancel;
        dialog.addEventListener('close',cancel,{once:true});
        head.insertBefore(stop,close);
        show(node('h3','预审进度'),output);
        for(const item of items){
          if(stopped||!live)break;
          notice.textContent='正在校对 '+(done+failed+1)+' / '+items.length;
          try{
            await call('run',{task:grant.task,id:item.id,llm});
            output.append(hint(item.id.slice(0,8)+' · 已生成建议'));done++;
          }catch(e){output.append(node('p',item.id.slice(0,8)+' · '+e.message));failed++;}
        }
        dialog.removeEventListener('close',cancel);
        if(!stopped)await cancel();
        stop.remove();llm.api_key='';
        notice.textContent='成功 '+done+' / '+items.length+' 稿，失败 '+failed+'。失败稿如需重试，请重新授权。';
        body.append(button('返回队列',queue));
      },true));
    selectionChanged();
    return panel;
  }
  // Opt-in, explicit scope: command planning never sends draft text to the provider.
  function commandDesk(items){
    const panel=node('details'),summary=node('summary','AI 管理'),controls=node('div');
    panel.id='reviewCommand';
    panel.append(summary,controls);
    const profileSelect=node('select');
    profileSelect.setAttribute('aria-label','管理模型接收方');
    profileSelect.add(new Option('请选择接收方',''));
    const key=input('管理模型 API Key','password'),instruction=node('textarea');
    instruction.rows=2;
    instruction.setAttribute('aria-label','管理命令');
    instruction.placeholder='例如：查待审，找出需要人工核对的稿件';
    instruction.maxLength=1000;
    const consent=input('同意发送管理元数据','checkbox');
    const externalConsent=input('同意外部管理元数据授权','checkbox');
    const scope=node('details'),scopeTitle=node('summary','选择稿件 · 0');
    scope.append(scopeTitle);
    const picked=items.filter(s=>!['withdrawn','closed'].includes(s.status)).map(s=>{
      const check=input('选择稿件 '+s.id,'checkbox');
      check.value=s.id;check.title=s.id;
      const label=name(s)+' · '+describe(s)+' · '+s.id.slice(0,8)+' #'+s.version;
      scope.append(labeled(label,check));
      return {s,check};
    });
    const selected=()=>picked.filter(x=>x.check.checked).map(x=>x.s);
    const invalidate=()=>{consent.checked=false;externalConsent.checked=false;updateGrant()};
    const sync=()=>{
      const n=selected().length;
      scopeTitle.textContent='选择稿件 · '+n;
      for(const {check} of picked)check.disabled=!check.checked&&n>=20;
      invalidate();
    };
    for(const {check} of picked)check.onchange=sync;
    const profiles=new Map(),externalProfiles=new Map();
    const planButton=button('生成操作计划',async()=>{
      const choice=profiles.get(profileSelect.value),rows=selected();
      const command=instruction.value.trim();
      if(!ai||!choice||!rows.length||rows.length>20||!command||!key.value.trim()||!consent.checked)
        throw Error('请选择接收方和 1–20 稿，填写命令与密钥，并确认元数据发送范围');
      const llm={base_url:choice.endpoint,model:choice.model,api_key:key.value.trim()};
      key.value='';
      let plan;
      try{plan=await call('command_plan',{instruction:command,items:rows.map(({id,version})=>({id,version})),recipient:choice,consent:true,llm});}
      finally{llm.api_key='';consent.checked=false;}
      displayPlan(plan,rows);
    },true);
    planButton.disabled=true;
    const stateHint=hint('展开后加载已登记的管理模型。');
    const byok=node('div');byok.hidden=!ai;
    byok.append(stateHint,profileSelect,key,
      labeled('同意向所选接收方发送此命令和所选稿件的管理元数据，不含投稿正文或反馈。',consent),planButton);
    const external=node('details'),receiver=node('select'),minutes=input('外部管理有效分钟','number');
    external.id='reviewExternalManager';
    receiver.setAttribute('aria-label','外部管理接收方');
    receiver.add(new Option('请选择已登记外部接收方',''));
    minutes.min=1;minutes.max=15;minutes.value=15;
    const permissions={query:'查询',inspect:'查看范围',flag:'标记建议',draft:'拟稿',authorize:'授权',return:'退修'};
    const checks=Object.entries(permissions).map(([action,label])=>{
      const check=input('允许 '+label,'checkbox');check.checked=['query','inspect'].includes(action);
      check.onchange=()=>{externalConsent.checked=false;updateGrant()};
      return {action,label,check};
    });
    const externalHint=hint('展开管理协作后，加载已登记的外部接收方。');
    const grantButton=button('生成外部管理授权',async()=>{
      const recipient=externalProfiles.get(receiver.value),rows=selected(),command=instruction.value.trim();
      const allowed_actions=checks.filter(x=>x.check.checked).map(x=>x.action);
      if(!recipient||!rows.length||rows.length>20||!command||!allowed_actions.length||!minutes.checkValidity()||
        !Number.isInteger(+minutes.value)||+minutes.value<1||+minutes.value>15||!externalConsent.checked)
        throw Error('请选择外部接收方、1–20 稿、允许动作和有效期，填写指令并确认授权范围');
      externalConsent.checked=false;key.value='';updateGrant();
      const grant=await call('manager_grant',{items:rows.map(({id,version})=>({id,version})),instruction:command,
        recipient,minutes:+minutes.value,allowed_actions,confirm:true});
      if(!live){grant.token='';return;}
      if(typeof grant.task!=='string'||typeof grant.token!=='string'||!grant.task||!grant.token||
        recipientKey(grant.recipient||{})!==recipientKey(recipient)||!Array.isArray(grant.allowed_actions)||
        grant.allowed_actions.length!==allowed_actions.length||new Set(grant.allowed_actions).size!==allowed_actions.length||allowed_actions.some(a=>!grant.allowed_actions.includes(a)))
        throw Error('凭证无法核验，请从有效授权核对或撤销任务，勿重复授权');
      const out=node('textarea');out.readOnly=true;out.rows=8;
      out.setAttribute('aria-label','外部管理凭证');
      const api=location.origin+'/api/review/';
      out.value=JSON.stringify({task:grant.task,token:grant.token,expires:grant.expires,recipient:grant.recipient,
        allowed_actions:grant.allowed_actions,claim:api+'manager_claim',propose:api+'manager_propose'},null,2);
      grant.token='';
      const forget=()=>{out.value=''};
      dialog.addEventListener('close',forget,{once:true});
      show(node('h3','外部管理授权'),hint(recipientName(recipient)+' · 有效至 '+time(grant.expires)),
        hint('凭证仅显示一次。交给所选外部 Agent 后，以 Authorization: Bearer <token>、X-OBL: 1 和 JSON POST 领取任务（task），再提交 task 与 intent。外部工具只领取所选稿件的管理元数据及指令，不能自行执行。'),
        ...(location.protocol==='http:'?[hint('明文 HTTP 请仅在可信局域网使用，不要公开凭证。')]:[]),out,
        row(button('复制外部管理凭证',async()=>{
          out.focus();out.select();
          try{await navigator.clipboard.writeText(out.value);notice.textContent='已复制'}
          catch{notice.textContent='已选中，可手动复制（局域网 HTTP 可能不支持自动复制）。'}
        }),button('返回队列',()=>{forget();out.remove();return queue()})));
    },true);
    const updateGrant=()=>{grantButton.disabled=!externalProfiles.has(receiver.value)||!selected().length||
      !checks.some(x=>x.check.checked)||!instruction.value.trim()||!minutes.checkValidity()||
      !Number.isInteger(+minutes.value)||+minutes.value<1||+minutes.value>15||!externalConsent.checked};
    externalConsent.onchange=updateGrant;updateGrant();
    external.append(node('summary','外部 Agent 管理授权'),externalHint,receiver,hint('允许提出的动作（不直接执行）'),
      ...checks.map(x=>labeled(x.label,x.check)),labeled('有效分钟（最多15分钟）',minutes),
      labeled('同意让此接收方领取所选稿件的管理元数据与指令。凭证可撤销；已被接收的数据无法追回。',externalConsent),grantButton);
    receiver.onchange=minutes.oninput=()=>{externalConsent.checked=false;updateGrant()};
    external.ontoggle=()=>{if(!external.open){externalConsent.checked=false;updateGrant()}};
    const direct=button('继续',async()=>{
      const text=instruction.value.trim();
      if(/抽检|精校|审校|校对/.test(text)){
        const matches=books.filter(b=>text.includes(b.title));
        const choice=matches.length===1?matches[0]:null;
        const chapter=text.match(/\bC\d{3}\w*/i)?.[0]?.toUpperCase();
        const url=new URL('admin.html?view=proof',location.href);
        if(choice)url.searchParams.set('book',choice.id);
        if(choice&&chapter)url.searchParams.set('chapter',chapter);
        sessionStorage.setItem('obl.proof.command',text);
        location.assign(url);return;
      }
      if(/求书|认领/.test(text)){
        const {items:requests}=await call('requests');
        const matched=requests.filter(r=>/待认领|无人认领|没人认领/.test(text)?r.status==='open':/已认领/.test(text)?r.status==='claimed':true);
        result.replaceChildren(node('strong','求书 · '+matched.length),...matched.map(r=>row(node('span',r.title+' · '+r.scope),hint(statusNames[r.status]))));
        return;
      }
      if(/投稿|待审|队列/.test(text)){location.assign('?view=queue');return;}
      notice.textContent='可以查求书、认领和待审投稿，或输入书名与抽检要求。';
    });
    const result=node('div');result.setAttribute('aria-live','polite');
    const shortcuts=row(direct,button('求书与认领',()=>location.assign('?view=requests')),button('抽检书稿',()=>{if(instruction.value.trim())sessionStorage.setItem('obl.proof.command',instruction.value.trim());location.assign('?view=proof')}));
    instruction.placeholder='查待审投稿、查看求书，或输入书名和抽检要求…';
    controls.append(instruction,shortcuts,result,scope,byok,external);
    const connection=node('details');
    connection.append(node('summary','模型与外部接入'));
    controls.append(connection);
    if(!picked.length){
      scope.hidden=true;external.hidden=true;
      byok.hidden=true;
      controls.append(hint('暂无待处理投稿，可直接审校书稿。'));
    }
    profileSelect.onchange=()=>{key.value='';consent.checked=false;};
    instruction.oninput=invalidate;
    dialog.addEventListener('close',()=>{key.value='';invalidate()},{once:true});
    let loaded=false;
    panel.ontoggle=()=>{
      if(!panel.open){key.value='';invalidate();return;}
      if(loaded)return;
      act(async()=>{
        const result=await call('command_profiles');
        if(!Array.isArray(result.recipients)||!Array.isArray(result.external_recipients))
          throw Error('无法读取已登记管理接收方');
        if(ai)for(const p of result.recipients){
          if(p.mode!=='byok'||!p.id||!p.endpoint||!p.model)continue;
          profiles.set(p.id,p);profileSelect.add(new Option(recipientName(p),p.id));
        }
        for(const p of result.external_recipients){
          if(p.mode!=='external'||!p.id||!p.label)continue;
          externalProfiles.set(p.id,p);receiver.add(new Option(recipientName(p),p.id));
        }
        connection.append(hint('内置模型 · '+([...profiles.values()].map(p=>p.label).join('、')||'未配置')),
          hint('外部工具 · '+([...externalProfiles.values()].map(p=>p.label).join('、')||'未配置')),
          hint('选定投稿或书稿后填写模型密钥。外部工具凭限时授权领取任务，只能提出计划。'));
        if(profiles.size===1)profileSelect.selectedIndex=1;
        if(externalProfiles.size===1)receiver.selectedIndex=1;
        loaded=true;
        stateHint.textContent=profiles.size?'仅可使用已登记模型；请选择本页稿件，最多 20 份。密钥不保存。':'暂无已登记的管理模型，仍可使用人工审核。';
        externalHint.textContent=externalProfiles.size?'仅可领取选中的 1–20 份稿件元数据，允许动作由管理员限定。':'暂无已登记的外部管理接收方。';
        planButton.disabled=!profiles.size||!picked.length;
        updateGrant();
      });
    };
    return panel;
  }
  const commandActions={sample:'公开章抽检',proofread:'公开章精校',query:'查询队列',inspect:'查看稿件',flag:'标记复核建议',draft:'拟稿建议',authorize:'授权单次交稿',return:'退修并重新授权',close:'结束处理',discard:'丢弃建议'};
  function displayPlan(plan,scope){
    const isMutation=['authorize','return','close','discard'].includes(plan?.action);
    if(!Object.prototype.hasOwnProperty.call(commandActions,plan?.action)||plan.requires_confirmation!==isMutation||!Array.isArray(plan.items))
      throw Error('管理计划无效，请重新生成');
    const original=new Map(scope.map(s=>[s.id,s]));
    const seen=new Set();
    if(plan.items.some(s=>!original.has(s.id)||original.get(s.id).version!==s.version||seen.has(s.id)||!seen.add(s.id)))
      throw Error('管理计划范围或版本已变化，请重新生成');
    const preview=node('section');preview.id='reviewCommandPreview';
    preview.append(node('h3',commandActions[plan.action]),
      hint(isMutation?'待确认计划 · 尚未执行':'只读查询或建议 · 未改动队列'));
    if(plan.task&&plan.recipient)preview.append(hint('外部 Agent 提案 · '+recipientName(plan.recipient)));
    for(const item of plan.items){
      const s=original.get(item.id);
      preview.append(node('strong',name(s)+' · '+describe(s)),
        hint('ID '+s.id+' · #'+s.version+' · '+(labels[s.status]||s.status)));
    }
    if(typeof plan.feedback==='string'&&plan.feedback.trim()){
      preview.append(node('strong',isMutation?'给投稿人的说明':'建议内容'),node('p',plan.feedback));
    }
    if(!plan.items.length)preview.append(hint('没有符合条件的稿件。'));
    if(isMutation){
      if(!plan.items.length||typeof plan.plan!=='string'||typeof plan.digest!=='string'||
        (['return','close'].includes(plan.action)&&!(typeof plan.feedback==='string'&&plan.feedback.trim())))
        throw Error('待确认计划缺少目标或校验信息');
      const effects={authorize:'授权一次交稿，旧底本需重新核验。',return:'清除当前待审候选，保留最近一轮原稿并重新授权交稿。',close:'结束处理并清除暂存稿，无法召回已经导出的副本。',discard:'丢弃 AI 建议，保留投稿文字。'};
      preview.append(hint(effects[plan.action]),hint('一次执行 '+plan.items.length+' 稿。底本或投稿版本变化时拒绝执行。'+
        (plan.expires?'有效至 '+time(plan.expires)+'。':'')+' 不会公开书稿或提交 Git。'));
      const execute=button('确认并执行',async()=>{
        execute.disabled=true;
        let result;
        try{result=await call('command_execute',{plan:plan.plan,digest:plan.digest,confirm:true});}
        catch(e){preview.append(hint('未收到成功结果，请刷新队列核对，勿盲目重试。'));throw e;}
        if(result.action!==plan.action||!Array.isArray(result.results)||result.results.length!==plan.items.length||
          result.results.some(x=>!seen.has(x.id)||!Number.isInteger(x.version))||new Set(result.results.map(x=>x.id)).size!==seen.size){
          preview.append(hint('结果无法核验，请刷新队列检查实际状态。'));throw Error('执行结果不完整');
        }
        const out=node('section');out.id='reviewCommandResult';
        out.append(node('h3','已完成 · '+commandActions[result.action]));
        for(const item of result.results)
          out.append(hint('ID '+item.id+' · #'+item.version+' · '+(labels[item.status]||item.status)),
            button('查看稿件 '+item.id.slice(0,8),()=>inspect(item.id)));
        show(out,button('返回队列',queue));
      },true);
      preview.append(execute);
    }else{
      for(const item of plan.items){
        if(['sample','proofread'].includes(plan.action)){
          const s=original.get(item.id);
          preview.append(button('选择公开章节范围 · '+s.chapter,()=>manuscript({...s,recipient:null,mode:plan.action==='sample'?'sample':'range'})));
        }else preview.append(button('查看稿件 '+item.id.slice(0,8),()=>inspect(item.id)));
      }
    }
    show(preview,button('返回队列',queue));
  }
  const proofStatus={unchecked:'未查',done:'已查',failed:'失败',running:'处理中',unknown:'结果未确认'};
  async function manuscript(initial={}){
    const select=label=>{const s=node('select');s.setAttribute('aria-label',label);return s};
    const book=select('公开书目'),chapter=select('所查章节'),mode=select('审校方式');
    const first=select('首段'),last=select('末段'),provider=select('审校接收方');
    const seed=input('抽检种子'),count=input('抽检段数','number');
    const parameter=(name,field)=>{
      const label=node('label',name,'proof-parameter');label.append(field);return label;
    };
    const sample=row(parameter('段数',count),parameter('固定种子',seed)),range=row(parameter('首段',first),parameter('末段',last));
    const form=node('section');form.id='reviewManuscript';
    const key=input('审校 API Key','password');
    const scopeInfo=hint('');
    const scope=()=>({book:book.value,edition,chapter:chapter.value});
    mode.add(new Option('本章抽检','sample'));mode.add(new Option('范围精校','range'));
    mode.value=initial.mode==='range'?'range':'sample';
    mode.onchange=()=>{sample.hidden=mode.value!=='sample';range.hidden=mode.value!=='range'};
    mode.onchange();
    count.min=1;count.max=120;seed.maxLength=128;
    seed.value=initial.seed||Array.from(crypto.getRandomValues(new Uint8Array(8)),b=>b.toString(16).padStart(2,'0')).join('');
    count.title='最多抽检段数';seed.title='相同种子和章节版本复现相同范围';
    for(const b of books)book.add(new Option(b.title+' · '+b.edition,b.id));
    if(initial.book)book.value=initial.book;
    if(!book.value)throw Error('当前书目未在本站公开');
    let revision,edition;
    let indexData;
    let profiles=[];
    const chosenProfile=()=>profiles.find(p=>p.id===provider.value)||null;
    async function index(){
      first.replaceChildren();last.replaceChildren();revision=null;indexData=null;
      if(!chapter.value){scopeInfo.textContent='没有可选择的公开章节。';return}
      const data=await call('proof_index',scope());
      if(!Array.isArray(data.ids)||typeof data.revision!=='string')throw Error('章节范围无法核验');
      const textIds=Array.isArray(data.text_ids)?data.text_ids:data.ids;
      const eligibleIds=Array.isArray(data.eligible_ids)?data.eligible_ids:data.ids;
      for(const id of textIds){first.add(new Option(id,id));last.add(new Option(id,id))}
      last.selectedIndex=Math.min(119,textIds.length-1);
      count.value=Math.max(1,Math.min(eligibleIds.length,8,Math.max(3,Math.ceil(eligibleIds.length/10))));
      indexData=data;
      revision=data.revision;
      scopeInfo.textContent='本站发布版 · '+edition+' · 本章 '+textIds.length+' 个文字段，其中 '+eligibleIds.length+' 段可提交模型。';
    }
    async function chapters(initialChapter){
      chapter.replaceChildren();first.replaceChildren();last.replaceChildren();revision=null;indexData=null;
      const published=books.find(b=>b.id===book.value);
      if(!published)throw Error('书目不在本站公开范围');
      const meta=await serverApi('book/'+encodeURIComponent(book.value));
      if(meta.edition!==published.edition||!Array.isArray(meta.toc))throw Error('发布版本已变，请刷新书架');
      edition=published.edition;
      for(const c of meta.toc)chapter.add(new Option(c.id+' · '+c.title,c.id));
      if(initialChapter){
        chapter.value=initialChapter;
        if(!chapter.value)throw Error('当前章节不在公开目录');
      }
      await index();
    }
    const argsFor=()=>{
      if(!revision||!indexData)throw Error('请先选择已载入的公开章节');
      const args={...scope(),mode:mode.value,recipient:chosenProfile()};
      if(mode.value==='sample'){
        if(!seed.value.trim()||!count.checkValidity()||!Number.isInteger(+count.value)||+count.value<1)
          throw Error('请输入有效抽检段数及种子');
        Object.assign(args,{count:+count.value,seed:seed.value.trim()});
      }else{
        if(!first.value||!last.value||last.selectedIndex<first.selectedIndex||last.selectedIndex-first.selectedIndex>=120)
          throw Error('请选择按原书顺序、不超过 120 段的精校范围');
        Object.assign(args,{first:first.value,last:last.value});
      }
      return args;
    };
    provider.add(new Option('仅人工核对 · 不外发',''));
    let profileError='';
    if(ai){
      try{
        const result=await call('command_profiles');
        if(!Array.isArray(result.recipients))throw Error('无法读取已登记模型');
        profiles=result.recipients.filter(p=>p.mode==='byok'&&p.id&&p.endpoint&&p.model);
        for(const p of profiles)provider.add(new Option(recipientName(p),p.id));
      }catch(e){profileError='管理模型暂不可用，仍可人工查看范围。'}
    }
    if(profiles.some(p=>recipientKey(p)===recipientKey(initial.recipient||{})))provider.value=initial.recipient.id;
    const manual=button('预览范围',async()=>{key.value='';await proofPreview(argsFor(),revision);},true);
    const natural=node('details');natural.hidden=!profiles.length;
    const instruction=node('textarea');instruction.rows=2;instruction.maxLength=1000;
    instruction.setAttribute('aria-label','审校指令');instruction.placeholder='例如：随机抽检本章 6 段，或精校第 1 至 5 段';
    const consent=input('同意发送审校管理元数据','checkbox');
    const aiPlan=button('AI 生成审校计划',async()=>{
      if(!revision||!chosenProfile()||!key.value.trim()||!instruction.value.trim()||!consent.checked)
        throw Error('请选择已登记模型，填写指令与密钥，并确认元数据发送范围');
      const recipient=chosenProfile();
      const llm={base_url:recipient.endpoint,model:recipient.model,api_key:key.value.trim()};
      let result;
      try{result=await call('command_plan',{instruction:instruction.value.trim(),proof_scope:scope(),recipient,consent:true,llm});}
      finally{llm.api_key='';consent.checked=false;}
      if(result.action==='proof_query'&&result.requires_confirmation===false){
        key.value='';
        notice.textContent='尚未生成明确范围 · 可审校 '+result.eligible+' 段。请补充指令或手动选择。';return;
      }
      const args=result.proof;
      if(!['proof_sample','proof_range'].includes(result.action)||result.requires_confirmation!==true||
        !args||!result.preview||args.book!==book.value||args.edition!==edition||args.chapter!==chapter.value||
        recipientKey(args.recipient||{})!==recipientKey(recipient)||
        args.mode!==(result.action==='proof_sample'?'sample':'range')||result.preview.revision!==revision){
        key.value='';throw Error('AI 计划范围或版本无法核验，请手动选择');
      }
      // Use the same current-plan and explicit manuscript-consent path as manual preview.
      await proofPreview(args,revision,key,result.preview.digest);
    });
    const draft=sessionStorage.getItem('obl.proof.command');
    if(draft&&profiles.length){instruction.value=draft;natural.open=true;provider.selectedIndex=1;}
    sessionStorage.removeItem('obl.proof.command');
    natural.append(node('summary','AI 审校'),hint('只输入审校指令，不要粘贴私稿或私人信息。仅发送选定章节的管理元数据和所填指令；生成范围后，还需确认正文接收方。'),
      instruction,key,labeled('同意向所选模型发送审校管理元数据及指令',consent),aiPlan);
    natural.ontoggle=()=>{if(!natural.open){consent.checked=false;key.value=''}};
    const invalidate=()=>{consent.checked=false;key.value='';};
    provider.onchange=invalidate;instruction.oninput=()=>consent.checked=false;
    book.onchange=()=>act(async()=>{invalidate();await chapters()});
    chapter.onchange=()=>act(async()=>{invalidate();await index()});
    first.onchange=()=>{if(last.selectedIndex<first.selectedIndex)last.selectedIndex=first.selectedIndex};
    await chapters(initial.chapter);
    if(initial.edition&&initial.edition!==edition)throw Error('当前阅读版次不是本站发布版，请从投稿队列选择');
    if(initial.count!=null)count.value=initial.count;
    if(initial.first&&initial.last){first.value=initial.first;last.value=initial.last}
    form.append(node('h1','书稿审校'),
      hint('只读本站正式发布版。可人工核对，抽检不等于全章精校。'),book,chapter,scopeInfo,mode,sample,range,
      hint('同一种子可复现抽检；精校含首末文字段，每次最多 120 段。'),provider,
      ...(profileError?[hint(profileError)]:[]),manual,natural);
    dialog.addEventListener('close',()=>{key.value='';consent.checked=false;},{once:true});
    show(form);
  }
  // Stored reports belong to the original model call, not to this selection
  // or to an individual paragraph. Overlapping later scopes can reuse them.
  function originalBatchReports(rows){
    const grouped=new Map(),selected=new Set(rows.map(r=>r.id));
    for(const r of rows){
      const x=r.result;
      if(!x||typeof x.batch!=='string'||typeof x.report!=='string'||grouped.has(x.batch))continue;
      const ids=Array.isArray(x.report_ids)&&x.report_ids.length&&x.report_ids.every(id=>typeof id==='string')&&
        new Set(x.report_ids).size===x.report_ids.length&&x.report_ids.includes(r.id)?x.report_ids:null;
      grouped.set(x.batch,{batch:x.batch,report_ids:ids,current_scope_ids:ids?.filter(id=>selected.has(id))??null,report:x.report});
    }
    return [...grouped.values()];
  }
  async function proofPreview(args,revision,key=input('审校 API Key','password'),expectedDigest){
    const p=await call('proof_plan',args);
    if(p.revision!==revision||(expectedDigest&&p.digest!==expectedDigest)){
      key.value='';throw Error('章节、模型接收方或计划已变化，请重新选择范围');
    }
    if(!Array.isArray(p.batches)||!Array.isArray(p.excluded)||p.book!==args.book||p.edition!==args.edition||
      p.chapter!==args.chapter||p.mode!==args.mode||(p.recipient?recipientKey(p.recipient):null)!==(args.recipient?recipientKey(args.recipient):null)){
      key.value='';throw Error('审校计划无法核验');
    }
    const rows=p.batches.flat(),profile=p.recipient;
    const waiting=p.batches.findIndex(b=>b.some(r=>r.status==='unchecked'));
    const kind=p.mode==='sample'?'抽检 · 种子 '+p.seed:'范围精校';
    const info=name(p)+' · '+p.edition+' · '+p.chapter;
    const countStatus=status=>rows.filter(r=>r.status===status).length;
    const completed=countStatus('done'),failed=countStatus('failed')+countStatus('unknown');
    const pending=countStatus('unchecked'),running=countStatus('running');
    if(completed!==p.completed||failed!==p.failed||completed+failed+pending+running!==rows.length){
      key.value='';throw Error('审校覆盖统计无法核验，请刷新结果');
    }
    const total=p.scope_total??p.total;
    const eligible=p.scope_eligible??Math.max(0,total-p.excluded.length);
    const outside=Math.max(0,p.total-total),unselected=Math.max(0,eligible-rows.length);
    const panel=node('section');panel.id='reviewManuscriptPreview';
    const summary=node('strong',kind+' · 入选 '+rows.length+' / '+total+' 段');
    const coverage=hint('模型已查 '+completed+' · 待查 '+pending+' · 处理中 '+running+' · 失败或未确认 '+failed);
    coverage.id='reviewManuscriptCoverage';coverage.setAttribute('aria-live','polite');
    const list=node('div'),actions=node('div');
    panel.append(row(button('‹ 调整范围',()=>{key.value='';return manuscript(args)}),button('刷新结果',()=>proofPreview(args,revision,key))),
      node('h3',info),summary,coverage,
      hint('计划 '+(p.requested??(p.mode==='sample'?args.count:total))+' 段 · 范围内未抽取 '+unselected+' · 排除 '+p.excluded.length+' · 章内范围外 '+outside),
      hint('章节版本 '+p.revision.slice(0,12)+' · '+(p.mode==='sample'?'抽检不代表全章通过':'仅检查选中范围')+' · 已查不等于无误。'),
      actions,list);
    const exclusions=(label,ids)=>{
      if(!ids.length)return;
      const d=node('details');
      d.append(node('summary',label+' · '+ids.length+' 段'),hint(ids.join('、')));actions.append(d);
    };
    if(Array.isArray(p.missing)&&Array.isArray(p.oversize)){
      exclusions('缺少原译，需人工检查',p.missing);
      exclusions('单段超长，需人工检查',p.oversize);
    }else exclusions('缺少原译或超长，需人工检查',p.excluded);
    if(profile){
      actions.append(hint('正文接收方：'+recipientName(profile)));
      if(waiting>=0){
        const ids=p.batches[waiting].filter(r=>r.status==='unchecked').map(r=>r.id);
        const consent=input('同意发送选中书稿','checkbox');
        const send=button('确认发送第 '+(waiting+1)+' 批 · '+ids.length+' 段',async()=>{
          if(!key.value.trim()||!consent.checked)throw Error('请填写当次模型密钥，并确认本批公开原译发送范围');
          const llm={base_url:profile.endpoint,model:profile.model,api_key:key.value.trim()};
          consent.checked=false;consent.disabled=true;send.disabled=true;
          let result;
          try{result=await call('proof_run',{...args,ids,batch:waiting,digest:p.digest,confirm:true,llm})}
          catch{
            key.value='';consent.disabled=true;send.disabled=true;
            notice.textContent='本批结果未确认，请刷新核对。不会自动重试。';return;
          }
          finally{llm.api_key=''}
          if(!live){key.value='';return;}
          await proofPreview(args,revision,key);
          if(!result.ok){key.value='';notice.textContent='本批审校未完成（模型调用或响应校验未通过），不是段落风险判定。不会自动重试，请人工核对。'}
        },true);
        const updateSend=()=>{send.disabled=consent.disabled||!key.value.trim()||!consent.checked};
        key.oninput=updateSend;consent.onchange=updateSend;updateSend();
        actions.append(key,labeled('同意向上述接收方发送第 '+(waiting+1)+' 批共 '+ids.length+' 段公开原译（仅这些段，产生一次模型调用）。',consent),
          hint('本批段号 · '+ids.join('、')),send);
      }else key.value='';
    }else actions.append(hint('仅人工查看，未调用模型。'));
    if(failed)actions.append(hint('失败或未确认表示审校尚未完成，不代表段落存在风险。'));
    for(const report of originalBatchReports(rows)){
      const ids=report.report_ids;
      const scope=ids?'范围 '+ids.join('、')+(report.current_scope_ids.length<ids.length?'；含本次未选段落':''):'原范围未记录，仅供参考';
      list.append(node('p','原批次报告（'+scope+'）\n'+report.report,'proof-report'));
    }
    for(const [i,batch] of p.batches.entries()){
      const part=node('section');
      part.append(node('strong','第 '+(i+1)+' 批'+(i===waiting&&profile?' · 下一批':'')));
      for(const r of batch){
        const result=r.result;
        part.append(hint(r.id+' · '+proofStatus[r.status]),node('p','原文 · '+r.original),node('p','现译 · '+r.text));
        if(typeof result?.suggestion==='string')part.append(node('p','候选 · '+result.suggestion,'proof-edit'));
      }
      list.append(part);
    }
    if(!rows.length)list.append(hint('没有入选的可审校段落，请人工核对排除项或调整范围。'));
    actions.append(button('下载审校报告',async()=>{
      const latest=await call('proof_plan',args);
      if(latest.revision!==revision||latest.digest!==p.digest)throw Error('计划已变化，请重新选择范围');
      const {book,edition,chapter,revision:version,mode,seed,total,scope_total,scope_eligible,eligible,requested,selected,excluded,missing,oversize,completed,failed,batches,recipient}=latest;
      saveJSON({format:'openbook/manuscript-review-report/1',book:{id:book,edition},chapter,revision:version,
        mode,seed,total,scope_total,scope_eligible,eligible,requested,selected,excluded,missing,oversize,completed,failed,recipient,
        original_batch_reports:originalBatchReports(batches.flat()),
        batches:batches.map(batch=>batch.map(({id,kind,text,status,result})=>({id,kind,previous:text,status,
          result:result?{batch:result.batch,suggestion:result.suggestion}:undefined})))},
        'manuscript-review-'+book+'-'+chapter+'.json');
    }));
    dialog.addEventListener('close',()=>{key.value='';},{once:true});
    show(panel);
  }
  async function queue(){
    if(view==='proof'){location.assign('/web/admin.html?view=queue');return;}
    let result=await call('list',{history,offset,limit:pageSize});
    if(!result.items.length&&offset){offset=0;result=await call('list',{history,offset,limit:pageSize});}
    const {items,next_offset}=result;
    const inbox=offset?[]:(await call('intake_list',{history})).items;
    const manage=view==='agent'&&!history;
    const title=history?'投稿历史':manage?'AI 总控':'投稿队列';
    show(row(node('h1',title),button('刷新',queue)));
    if(history===false){
      const {tasks}=await call('tasks');
      if(tasks.length){
        const active=node('details');active.append(node('summary','有效授权 · '+tasks.length));
        for(const t of tasks){
          if(t.mode==='manager'){
            const states={issued:'待领取',claimed:'待提案',proposed:'待人工核对',executed:'已执行'};
            const label=hint((t.recipient?.label||'外部 Agent')+' · 管理协作 · '+(states[t.manager_state]||'状态未确认')+' · '+time(t.expires));
            label.title=t.task;
            const line=row(label);
            if(t.has_proposal&&t.manager_state==='proposed')line.append(button('查看管理提案',async()=>{
              const plan=await call('manager_preview',{task:t.task});
              if(plan.task!==t.task||!Array.isArray(plan.items))throw Error('管理提案无法核验，请刷新队列');
              displayPlan(plan,plan.items);
            }));
            line.append(button('撤销管理授权',async()=>{await call('revoke',{task:t.task});await queue()}));
            active.append(line);
          }else{
            const label=hint((t.recipient?t.recipient.label:t.mode+'（旧授权）')+' · 剩余 '+t.remaining+' 稿次 · '+time(t.expires));
            label.title=t.task;
            active.append(row(label,button('撤销授权',async()=>{await call('revoke',{task:t.task});await queue()})));
          }
        }
        body.append(active);
      }
      if(manage){
        const command=commandDesk(items);
        body.append(command);
        command.open=true;
      }
    }
    const checks=[],entries=[];
    for(const s of items){
      const b=button(name(s),()=>inspect(s.id));b.className='review-open';
      b.title=describe(s)+' · '+s.id;b.id='review-entry-'+s.id;
      b.append(hint(s.edition+' · '+s.chapter+' · '+s.id.slice(0,8)));
      const status=node('span',s.has_draft&&s.status==='pending'?'待核对建议':labels[s.status]);
      if(!history&&eligible(s)){
        const check=input(s.id,'checkbox');check.title='选入委托预审';check.setAttribute('aria-describedby',b.id);
        entries.push(row(check,b,status));checks.push({s,check});
      }else entries.push(row(b,status));
    }
    if(checks.length)body.append(batch(checks));
    if(inbox.length&&manage){
      const a=node('a','投稿与反馈 · '+inbox.length+' 待处理 →');a.href='?view=queue';body.append(a);
    }else for(const item of inbox){
      const b=button(item.title,()=>inspectIntake(item));b.className='review-open';
      b.append(hint(kinds[item.kind]+' · '+time(item.updated)));
      body.append(row(b,node('span',states[item.status])));
    }
    if(!items.length&&!manage&&!inbox.length)body.append(hint(history?'没有历史投稿。':'暂无待处理稿件。'));
    body.append(...entries);
    if(offset||Number.isInteger(next_offset)){
      const previous=button('上一页',async()=>{offset=Math.max(0,offset-pageSize);await queue()});
      previous.disabled=offset===0;
      const next=button('下一页',async()=>{offset=next_offset;await queue()});
      next.disabled=!Number.isInteger(next_offset);
      body.append(row(previous,hint('第 '+(Math.floor(offset/pageSize)+1)+' 页 · '+items.length+' 稿'),next));
    }
  }
  async function inspect(id){
    const s=await call('inspect',{id}),version=s.version;
    const update=async(action,args={})=>{await call(action,{id,version,...args});await inspect(id)};
    show(row(button('‹ 投稿队列',queue),node('strong',labels[s.status])),node('h3',name(s)),hint(describe(s)),node('p',s.note));
    if(s.feedback)body.append(hint(s.feedback));
    if(s.status==='pending'||s.status==='prepared')body.append(hint('投稿人授权：'+(s.recipient?recipientName(s.recipient):'仅人工审核（不对外发送）')));
    if(s.status==='authorized')body.append(hint('授权至 '+time(s.expires)));
    if(['requested','authorized'].includes(s.status))body.append(button('授权单次交稿',()=>update('authorize'),true));
    if(s.stale)body.append(hint('底本已变化。请退修后重新核对。'));
    if(s.prior?.changes?.length){
      const prior=node('details');prior.append(node('summary','上一轮原投稿'));
      for(const c of s.prior.changes)prior.append(node('strong',c.id),hint('底本 · '+c.previous),node('p','投稿 · '+c.text));
      body.append(prior);
    }
    if(s.draft){
      body.append(node('h3','预审建议'),node('p',s.draft.report));
      if(s.status==='pending')body.append(button('丢弃建议',()=>update('discard')));
    }
    const choices=[];
    for(const [i,c] of s.changes.entries()){
      const part=node('section'),pick=input(c.id,'checkbox');
      pick.disabled=s.stale||s.status!=='pending';
      const draft=input("采用建议 "+c.id,"checkbox");
      choices.push({pick,c,draft});
      part.append(labeled(c.id,pick),hint('原文 · '+(s.originals?.[i]?.original||'—')),hint('底本 · '+c.previous),node('p','投稿 · '+c.text));
      const proposed=s.draft?.edits?.[c.id];
      if(typeof proposed==='string'){
        draft.disabled=pick.disabled;
        draft.onchange=()=>{if(draft.checked)pick.checked=true};
        pick.onchange=()=>{if(!pick.checked)draft.checked=false};
        part.append(labeled('采用建议 · '+proposed,draft));
      }
      body.append(part);
    }
    if(!s.stale&&s.status==='pending')body.append(button('导出选中改稿',async()=>{
      const selected=choices.filter(x=>x.pick.checked).map(x=>x.c.id);
      const use_draft=choices.filter(x=>x.draft.checked&&x.pick.checked).map(x=>x.c.id);
      if(!selected.length)throw Error('请先选中段落');
      if(!confirm(describe(s)+'\n已核对权利和差异，导出 '+selected.map(id=>id+(use_draft.includes(id)?'（建议）':'（投稿）')).join('、')+' 供 Git 审核？不会直接发布。'))return;
      saveJSON(await call('prepare',{id,version,selected,use_draft,confirm:true}));await inspect(id);
    },true));
    if(s.status==='prepared'){
      const digest=node('details');digest.append(node('summary','候选稿校验摘要'),hint(s.prepared_digest||'旧候选稿未保存，请刷新核验。'));
      body.append(hint('仅已导出，尚未发布。提交 PR 前再次核查撤回状态。'),digest,
        button('重新下载候选稿',async()=>{
          try{saveJSON(await call('reexport',{id,version}));await inspect(id);}
          catch(e){await inspect(id);throw e;}
        }));
    }
    if(!['withdrawn','closed'].includes(s.status)){
      const feedback=input('给投稿人的说明');
      const send=action=>async()=>{
        if(!feedback.value.trim())throw Error('请填写说明');
        if(confirm((action==='return'?'退修并重新授权，保留上一轮原投稿。':'结束处理，将清除暂存稿。')+'投稿人将看到以下说明：\n'+feedback.value))await update(action,{feedback:feedback.value});
      };
      const line=row(feedback);
      if(['pending','prepared'].includes(s.status))line.append(button('退修',send('return')));
      line.append(button('结束',send('close')));body.append(line);
    }
    const log=node('details');log.append(node('summary','处理记录'));
    for(const e of s.events)log.append(hint([time(e.at),e.actor,e.action,e.hash].join(' · ')));
    body.append(log);
  }
  if(admin)act(view==='requests'?requests:view==='proof'?()=>manuscript(current):queue);
  else pages[initial][1]();
}
