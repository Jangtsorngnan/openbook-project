// Readers return only metadata and ordered plain-text blocks, never HTML or paths.
const clean=s=>(s||'').replace(/\s+/g,' ').trim();
const paragraph=(text,kind='paragraph')=>({text:text.trim(),kind});
const titleOf=name=>name.replace(/\.[^.]+$/,'');
const language=text=>/[ぁ-ヿ]/.test(text)?'ja':/[\u3400-\u9fff]/.test(text)?'zh':/\b(der|die|das|und|ist)\b/i.test(text)?'de':'';
function result(source,title,author,lang,blocks,extra={}){
  return {project:{title:clean(title),author:clean(author),source_language:lang,public_source:source,...extra},blocks};
}
export function fragment(html){
  const t=document.implementation.createHTMLDocument('').createElement('template');
  t.innerHTML=html;
  t.content.querySelectorAll('script,style,noscript,iframe,form,nav,footer,header,rt,rp,[hidden]').forEach(n=>n.remove());
  for(const br of t.content.querySelectorAll('br'))br.replaceWith('\n');
  return t.content;
}
function htmlWork(text,name){
  const doc=fragment(text);
  const get=selector=>doc.querySelector(selector)?.textContent;
  const meta=key=>doc.querySelector('meta[name="'+key+'" i]')?.content;
  const ao=doc.querySelector('.main_text');
  const pg=doc.querySelector('meta[name="dc.title" i],#pg-start-separator')&&/project gutenberg/i.test(text);
  if(!ao&&!pg)throw Error('请选青空文庫或古登堡的作品正文文件');
  doc.querySelectorAll('#pg-header,#pg-footer,.pg-boilerplate,.bibliographical_information,.after_text,.notation_notes').forEach(n=>n.remove());
  const title=(ao?get('.title'):meta('dc.title'))||get('title')||titleOf(name);
  const author=ao?get('.author'):meta('dc.creator');
  const blocks=[];
  function walk(node){
    let buffer='';
    function flush(){
      for(const line of buffer.split('\n'))if(line.trim())blocks.push(paragraph(line));
      buffer='';
    }
    for(const child of node.childNodes){
      if(child.nodeType===3){buffer+=child.textContent;continue}
      if(child.nodeType!==1)continue;
      if(child.matches('div,section,article,blockquote,main')){flush();walk(child)}
      else if(child.matches('h1,h2,h3,h4,h5,h6,p,pre,li')){
        flush();blocks.push(paragraph(child.textContent,child.tagName.startsWith('H')?'heading':'paragraph'));
      }else buffer+=child.textContent;
    }
    flush();
  }
  walk(ao||doc);
  return result(ao?'青空文庫':'Project Gutenberg',title,author,ao?'ja':meta('dc.language')||language(text),blocks);
}
function tei(text){
  if(/<!DOCTYPE|<!ENTITY/i.test(text))throw Error('请使用不带外部声明的 TEI 文件');
  const doc=new DOMParser().parseFromString(text,'application/xml');
  const body=doc.querySelector('TEI text body');
  if(!body||doc.querySelector('parsererror'))throw Error('未找到 TEI 正文');
  const get=sel=>doc.querySelector(sel)?.textContent;
  const title=get('titleStmt title[type=main]')||get('titleStmt title');
  const author=get('titleStmt author');
  body.querySelectorAll('fw,note,choice > reg,choice > corr,choice > expan').forEach(n=>n.remove());
  const blocks=[];
  for(const n of body.querySelectorAll('head,p,l,item,stage,speaker')){
    if(n.parentElement.closest('head,p,l,item,stage,speaker'))continue;
    blocks.push(paragraph(clean(n.textContent),n.localName==='head'?'heading':'paragraph'));
  }
  const lang=doc.querySelector('text')?.getAttribute('xml:lang')||doc.querySelector('langUsage language')?.getAttribute('ident');
  return result('TEI XML',title,author,lang==='deu'?'de':lang||language(body.textContent),blocks,
    {rights_notice:clean(get('publicationStmt availability')).slice(0,500)});
}
function poetry(text,name){
  const data=JSON.parse(text),poems=Array.isArray(data)?data:[data],authors=new Set(),blocks=[];
  if(!poems.length||poems.length>10000)throw Error('请选单个诗集文件');
  for(const p of poems){
    const lines=p?.paragraphs||p?.content;
    if(!Array.isArray(lines)||!lines.every(t=>typeof t==='string')||typeof (p.title||p.rhythmic)!=='string')throw Error('未识别的诗集格式，请选含标题和诗句的 JSON');
    const author=typeof p.author==='string'?p.author:'';
    if(author)authors.add(author);
    if(poems.length>1)blocks.push(paragraph([p.title||p.rhythmic,author].filter(Boolean).join(' · '),'heading'));
    blocks.push(paragraph(lines.join('\n'),'quote'));
  }
  return result('Chinese Poetry',poems.length===1?poems[0].title||poems[0].rhythmic:titleOf(name),
    authors.size===1?[...authors][0]:'', 'zh',blocks);
}
function plain(text,name){
  const parts=s=>s.split(/\n[ \t]*\n+/).map(t=>paragraph(t));
  const start=/^\s*\*{3}\s*START OF (?:THE|THIS) PROJECT GUTENBERG[^\n]*/im.exec(text);
  if(start){
    const head=text.slice(0,start.index),body=text.slice(start.index+start[0].length);
    const end=/^\s*\*{3}\s*END OF (?:THE|THIS) PROJECT GUTENBERG/im.exec(body);
    const lang=head.match(/^Language:[ \t]*(.+)/im)?.[1].trim();
    const id=head.match(/eBook #(\d+)/i)?.[1];
    return result('Project Gutenberg',head.match(/^Title:[ \t]*(.+)/im)?.[1]||titleOf(name),
      head.match(/^Author:[ \t]*(.+)/im)?.[1],({German:'de',English:'en',Chinese:'zh',Japanese:'ja'})[lang]||language(body),
      parts(body.slice(0,end?.index)),id?{source_url:'https://www.gutenberg.org/ebooks/'+id}:{});
  }
  const sections=text.split(/^-{10,}[ \t]*$/m);
  if((sections.length>=3&&/ルビ|注記/.test(sections[1]))||/^底本：/m.test(text)){
    const [title,author]=sections[0].trim().split('\n');
    const body=sections.length>=3?sections.slice(2).join('\n'):text.split('\n').slice(2).join('\n');
    return result('青空文庫',title,author,'ja',body.split(/^底本：/m)[0].split('\n').map(t=>paragraph(t.replace(/《[^》\n]*》|｜|［＃[^］\n]*］/g,''))));
  }
  return result('TXT',titleOf(name),'',language(text),parts(text),{processing_status:'raw'});
}
export function parseFile(name,bytes){
  let text;
  try{text=new TextDecoder('utf-8',{fatal:true}).decode(bytes)}
  catch{
    try{text=new TextDecoder('shift_jis',{fatal:true}).decode(bytes)}
    catch{throw Error('请先将文件另存为 UTF-8')}
    if(!/青空文庫|class="main_text"|^底本：/m.test(text))throw Error('请先将文件另存为 UTF-8');
  }
  if(text.includes('\0'))throw Error('请选文本文件');
  text=text.replace(/\r\n?/g,'\n').trim();
  if(/\.json$/i.test(name))return poetry(text,name);
  if(/\.xml$/i.test(name))return tei(text);
  if(/\.x?html?$/i.test(name))return htmlWork(text,name);
  if(/\.txt$/i.test(name))return plain(text,name);
  throw Error('暂不支持这种文件');
}
