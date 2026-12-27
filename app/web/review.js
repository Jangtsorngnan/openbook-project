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
  const eligible=s=>s.status==='pending'&&s.recipient&&!s.has_draft&&(s.recipient.mode!=='byok'||ai);
  let history=false,offset=0;
  const pageSize=50;
  function issues(){
    const a=node('a','求书 · 认领 · 推荐书库');
    a.href='https://github.com/Jangtsorngnan/openbook-public-library/issues';
    a.target='_blank';a.rel='noopener noreferrer';a.className='review-hint';
    return a;
  }
  async function visitor(){
    const receipt=input('粘贴私密回执','password');
    const check=button('查进度',()=>progress(receipt.value.trim()));
    show(node('h3','已有申请'),row(receipt,check),issues());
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
    let pendingRequest=null;
    const submit=button('申请校订',async()=>{
      if(!note.value.trim()||!chapter.value)throw Error('请选择章节并说明校订范围');
      const payload={book:book.value,edition:books.find(b=>b.id===book.value).edition,chapter:chapter.value,note:note.value};
      const signature=JSON.stringify(payload);
      if(pendingRequest?.signature!==signature)pendingRequest={signature,key:Array.from(crypto.getRandomValues(new Uint8Array(32)),b=>b.toString(16).padStart(2,'0')).join('')};
      const result=await call('apply',{...payload,request_key:pendingRequest.key});
      pendingRequest=null;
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
          if(stopped||!dialog.open)break;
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
    panel.append(summary,hint('通过自然语言查询队列或准备有限管理操作。不会自动执行、校对正文或发布。'),controls);
    const profileSelect=node('select');
    profileSelect.setAttribute('aria-label','管理模型接收方');
    profileSelect.add(new Option('请选择接收方',''));
    const key=input('管理模型 API Key','password'),instruction=node('textarea');
    instruction.rows=2;
    instruction.setAttribute('aria-label','管理命令');
    instruction.placeholder='例如：查待审，找出需要人工核对的稿件';
    instruction.maxLength=1000;
    const consent=input('同意发送管理元数据','checkbox');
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
    const sync=()=>{
      const n=selected().length;
      scopeTitle.textContent='选择稿件 · '+n;
      for(const {check} of picked)check.disabled=!check.checked&&n>=20;
      consent.checked=false;
    };
    for(const {check} of picked)check.onchange=sync;
    const profiles=new Map();
    const planButton=button('生成操作计划',async()=>{
      const choice=profiles.get(profileSelect.value),rows=selected();
      const command=instruction.value.trim();
      if(!choice||!rows.length||rows.length>20||!command||!key.value.trim()||!consent.checked)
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
    controls.append(stateHint,profileSelect,scope,instruction,key,
      labeled('同意向所选接收方发送此命令和所选稿件的管理元数据，不含投稿正文或反馈。',consent),planButton);
    profileSelect.onchange=()=>{key.value='';consent.checked=false;};
    instruction.oninput=()=>consent.checked=false;
    let loaded=false;
    panel.ontoggle=()=>{
      if(!panel.open){key.value='';consent.checked=false;return;}
      if(loaded)return;
      act(async()=>{
        const result=await call('command_profiles');
        if(!Array.isArray(result.recipients))throw Error('无法读取管理模型');
        for(const p of result.recipients){
          if(p.mode!=='byok'||!p.id||!p.endpoint||!p.model)continue;
          profiles.set(p.id,p);profileSelect.add(new Option(recipientName(p),p.id));
        }
        loaded=true;
        stateHint.textContent=profiles.size?'仅可使用已登记模型；请选择本页稿件，最多 20 份。密钥不保存。':'暂无已登记的管理模型，仍可使用人工审核。';
        planButton.disabled=!profiles.size||!picked.length;
      });
    };
    return panel;
  }
  const commandActions={query:'查询队列',inspect:'查看稿件',flag:'标记复核建议',draft:'拟稿建议',authorize:'授权单次交稿',return:'退修并重新授权',close:'结束处理',discard:'丢弃建议'};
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
      for(const item of plan.items)preview.append(button('查看稿件 '+item.id.slice(0,8),()=>inspect(item.id)));
    }
    show(preview,button('返回队列',queue));
  }
  async function queue(){
    let result=await call('list',{history,offset,limit:pageSize});
    if(!result.items.length&&offset){offset=0;result=await call('list',{history,offset,limit:pageSize});}
    const {items,next_offset}=result;
    const toggle=button(history?'当前投稿':'历史记录',async()=>{history=!history;offset=0;await queue();});
    show(row(node('strong',history?'投稿历史':'投稿队列'),toggle,button('刷新',queue)));
    if(history===false){
      const {tasks}=await call('tasks');
      if(tasks.length){
        const active=node('details');active.append(node('summary','有效授权 · '+tasks.length));
        for(const t of tasks){
          const label=hint((t.recipient?t.recipient.label:t.mode+'（旧授权）')+' · 剩余 '+t.remaining+' 稿次 · '+time(t.expires));
          label.title=t.task;
          active.append(row(label,button('撤销授权',async()=>{await call('revoke',{task:t.task});await queue()})));
        }
        body.append(active);
      }
      body.append(issues());
      if(ai&&items.length)body.append(commandDesk(items));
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
    if(!items.length)body.append(hint(history?'没有历史投稿。':'暂无待处理稿件。'));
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
  act(admin?queue:visitor);
}
