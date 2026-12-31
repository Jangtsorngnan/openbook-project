// Source adapters return plain text blocks. Never insert a remote page in the reader.
import {sha256} from './sha256.js?v=1';
import {fragment,parseFile} from './text-formats.js?v=1';
const enc=new TextEncoder();
const limit=8*1024*1024;
async function download(url,signal,budget=limit){
  const response=await fetch(url,{signal,credentials:'omit',redirect:'error',referrerPolicy:'no-referrer'});
  if(!response.ok)throw Error('文库暂不可用（'+response.status+'）');
  const reader=response.body.getReader(),parts=[];
  let size=0;
  for(;;){
    const {done,value}=await reader.read();
    if(done)break;
    size+=value.byteLength;
    if(size>budget){await reader.cancel();throw Error('导入内容超过 8 MB，请分章导入')}
    parts.push(value);
  }
  return new Uint8Array(await new Blob(parts).arrayBuffer());
}
async function wikisource(url,signal){
  const lang=url.hostname.split('.')[0],origin='https://'+lang+'.wikisource.org';
  const page=decodeURIComponent(url.pathname.replace(/^\/(wiki|zh(?:-[a-z]+)?)\//i,'')).replaceAll('_',' ').trim();
  if(!page||page.startsWith('/')||page.includes(':')||url.searchParams.has('oldid'))throw Error('请使用作品正文页的永久标题链接');
  let budget=limit;
  const urlOf=title=>origin+'/wiki/'+encodeURIComponent(title.replaceAll(' ','_')).replaceAll('%2F','/');
  const revisionUrl=revision=>origin+'/w/index.php?oldid='+revision;
  const normalize=title=>title.replaceAll('_',' ').trim();
  const readPage=async (title,root=false)=>{
    const api=new URL('/w/api.php',origin);
    api.search=new URLSearchParams({action:'parse',format:'json',formatversion:'2',origin:'*',prop:'text|revid',...(root?{redirects:'1'}:{}),page:title});
    const data=await download(api,signal,budget);
    budget-=data.length;
    const {parse}=JSON.parse(new TextDecoder().decode(data));
    if(!parse?.text||typeof parse.title!=='string'||(parse.ns!=null&&parse.ns!==0)||!Number.isSafeInteger(parse.revid)||parse.revid<=0||(!root&&normalize(parse.title)!==title))throw Error('未找到正文，请使用作品页或章节页');
    const doc=fragment(parse.text);
    const author=doc.querySelector('#headerContainer a[title^="Author:"],#headerContainer a[title^="作者:"],#header_author_text,#navigationHeader a[title^="作者:"],#navigationHeader a[title^="Author:"]')?.textContent.trim()||'';
    const notice=doc.querySelector('.licensetpl_short,.licenseContainer,.licensetpl')?.textContent.trim().replace(/\s+/g,' ').slice(0,500)||'';
    doc.querySelectorAll('script,style,noscript,iframe,form,nav,footer,header,table,.noprint,.mw-editsection,.mw-hidden-catlinks,.licenseContainer,.licensetpl,.license,.ws-noexport,.ws-header,.ws-footer,.reference,.references,.pagenum,.navbox,#headerContainer,#navigationHeader,#navigationFooter,#headertemplate,#footertemplate,#toc,.toc,.catlinks,[hidden]').forEach(n=>n.remove());
    const blocks=[],links=new Map();
    let hasProse=false;
    for(const node of doc.querySelectorAll('h2,h3,h4,h5,h6,p,dd,blockquote,pre,.poem,li')){
      if(node.matches('blockquote,.poem,dd,li')&&node.querySelector('p,pre,dd,li'))continue;
      const text=node.textContent.trim().replace(/[ \t]*\n[ \t]*/g,'\n');
      if(!text)continue;
      const section=/^H\d$/.test(node.tagName);
      const heading=section||(!blocks.length&&text===parse.title);
      if(!heading&&!hasProse){
        // Only link-only blocks are eligible for a direct chapter list.
        const refs=[...node.querySelectorAll('a[href]')];
        if(!refs.length||refs.map(a=>a.textContent).join('').replace(/\s/g,'')!==text.replace(/\s/g,''))hasProse=true;
        else for(const a of refs)links.set(a.getAttribute('href'),a.textContent.trim());
      }
      blocks.push({text,kind:heading?'heading':node.closest('blockquote,.poem')?'quote':'paragraph',
        ...(section?{level:Number(node.tagName[1])-1}:{})});
    }
    if(!blocks.some(b=>b.kind!=='heading'))throw Error('没有识别到正文，请打开具体篇章再导入');
    return {blocks,links,hasProse,completeText:doc.textContent.replace(/\s/g,'')===blocks.map(b=>b.text).join('').replace(/\s/g,''),title:normalize(parse.title),revision:parse.revid,author,notice};
  };
  const work=await readPage(page,true);
  const project={title:work.title,author:work.author,source_language:lang,source_url:urlOf(work.title),public_source:'维基文库',
    source_revision:String(work.revision),source_revision_url:revisionUrl(work.revision),rights_notice:work.notice};
  if(work.hasProse||work.links.size<2)return {blocks:work.blocks,project};

  // Recognize only explicit, same-work, direct subpages on the canonical wiki.
  // No recursive crawl, external URL, namespace, anchor or query is followed.
  if(!work.completeText)throw Error('目录页内容不明确，请分章导入');
  if(work.links.size>24)throw Error('目录页章节过多，请分章导入');
  const children=new Map();
  for(const [href,label] of work.links){
    let target,title;
    try{target=new URL(href,origin);title=normalize(decodeURIComponent(target.pathname.slice(6)));}
    catch{throw Error('目录页包含不明确的章节链接，请分章导入')}
    if(target.origin!==origin||target.username||target.password||target.search||target.hash||!target.pathname.startsWith('/wiki/')||!title.startsWith(work.title+'/')||!title.slice(work.title.length+1)||title.slice(work.title.length+1).includes('/')||title.includes(':')||children.has(title))throw Error('目录页包含不明确的章节链接，请分章导入');
    children.set(title,label||title.slice(work.title.length+1));
  }
  const groups=[],pages=[{title:work.title,url:urlOf(work.title),revision:work.revision,revision_url:revisionUrl(work.revision),rights_notice:work.notice}];
  for(const [title,label] of children){
    signal?.throwIfAborted();
    const child=await readPage(title);
    if(!child.hasProse||!child.blocks.some(b=>b.kind!=='heading'))throw Error('目录页包含非正文子页，请分章导入');
    if(child.blocks[0]?.kind!=='heading'||child.blocks[0].text!==label)child.blocks.unshift({kind:'heading',level:1,text:label});
    groups.push(child.blocks);
    pages.push({title,url:urlOf(title),revision:child.revision,revision_url:revisionUrl(child.revision),rights_notice:child.notice});
  }
  project.source_pages=pages;
  // Identity includes the ordered revisions of every page, not just the index.
  project.source_revision=await sha256(enc.encode(JSON.stringify(pages.map(p=>[p.title,p.revision]))));
  return {blocks:groups.flat(),groups,project};
}

async function fileWork(name,data){
  if(!data.length||data.length>limit)throw Error('请选不超过 8 MB 的非空正文文件');
  const work=parseFile(name,data);
  work.project.source_file=name;
  work.project.source_revision=await sha256(data);
  return work;
}
async function fromDevice(file){
  if(file.size>limit)throw Error('文件超过 8 MB，请分章导入');
  if(!/\.zip$/i.test(file.name))return fileWork(file.name,new Uint8Array(await file.arrayBuffer()));
  const {unzip}=await import('./browser-library.js?v=15');
  const files=await unzip(file);
  if([...files.keys()].some(k=>k.endsWith('manifest.json')))throw Error('OpenBook 书籍包请用「导入书籍包」');
  const texts=[...files].filter(([p])=>!p.startsWith('__MACOSX/')&&/\.(txt|x?html?|xml|json)$/i.test(p));
  if(texts.length!==1)throw Error('请解压后选择一个正文文件');
  return fileWork(texts[0][0].split('/').pop(),texts[0][1]);
}
async function fromUrl(input,signal){
  const url=new URL(input);
  if(url.protocol!=='https:'||url.username||url.password||url.port)throw Error('请用 HTTPS 正文链接');
  if(/^[a-z][a-z-]{0,19}(?:\.m)?\.wikisource\.org$/.test(url.hostname))return wikisource(url,signal);
  if(url.hostname==='github.com'&&url.pathname.includes('/blob/')){
    url.hostname='raw.githubusercontent.com';url.pathname=url.pathname.replace('/blob/','/');
  }
  if(url.hostname==='raw.githubusercontent.com'&&/^\/(chinese-poetry\/chinese-poetry\/.+\.json|deutschestextarchiv\/[^/]+\/.+\.xml)$/i.test(url.pathname)){
    url.search='';url.hash='';
    const work=await fileWork(decodeURIComponent(url.pathname.split('/').pop()),await download(url,signal));
    work.project.source_url=url.href;
    return work;
  }
  throw Error('请使用维基文库正文、诗集 JSON 或德国文本档案馆的 GitHub 文件链接。其他来源请选择文件。');
}
// Split oversized texts for the reader without treating these cuts as editorial chapter titles.
function chaptersOf(blocks){
  const chapters=[];
  let chapter=[],size=0;
  for(const block of blocks){
    if(!block.text)continue;
    if(chapter.length&&(size+block.text.length>24000||chapter.length>=160)&&chapter.at(-1).kind!=='heading'){
      chapters.push(chapter);chapter=[];size=0;
    }
    if(block.kind==='heading')block.level??=1;
    chapter.push(block);size+=block.text.length;
  }
  if(chapter.length)chapters.push(chapter);
  if(chapters.length>999)throw Error('章节过多，请分册导入');
  return chapters;
}
export async function readWork(input,signal){
  const {project,blocks,groups}=await (typeof input==='string'?fromUrl(input,signal):fromDevice(input));
  const first=blocks.find(b=>b.kind!=='heading'&&b.text);
  if(!first||!project.title)throw Error('未找到书名或正文，请选具体篇章');
  project.processing_status??='parsed';
  const id='text-'+(project.source_url&&!project.source_file?await sha256(enc.encode(project.source_url+'@'+project.source_revision)):project.source_revision);
  const bytes=value=>enc.encode(JSON.stringify(value,null,2));
  const files=new Map([['数据/项目.json',bytes(project)]]);
  const chapters=groups?groups.flatMap(chaptersOf):chaptersOf(blocks);
  if(chapters.length>999)throw Error('章节过多，请分册导入');
  chapters.forEach((chapter,i)=>{
    const code='C'+String(i+1).padStart(3,'0');
    chapter.forEach((b,j)=>b.id=code+'-B'+String(j+1).padStart(4,'0'));
    files.set('数据/原文/'+code+'.json',bytes(chapter));
  });
  return {id,files,summary:{title:project.title,author:project.author,public_source:project.public_source,
    source_revision:project.source_revision,processing_status:project.processing_status,...(groups?{source_pages:groups.length}:{})},
    preview:first.text.slice(0,120),source:project.source_url};
}
