// Same DOCX writer for the reader and Skill. ZIP entries use plain storage.
const enc=new TextEncoder();
const crcTable=Uint32Array.from({length:256},(_,v)=>{
  for(let i=0;i<8;i++)v=(v>>>1)^((v&1)?0xedb88320:0);
  return v;
});
function header(...fields){
  const b=new Uint8Array(fields.length*2),v=new DataView(b.buffer);
  fields.forEach((x,i)=>v.setUint16(i*2,x,true));
  return b;
}
function archive(files){
  const data=[],dir=[];
  let offset=0;
  for(const [name,value] of files){
    const file=enc.encode(name),b=typeof value==='string'?enc.encode(value):value;
    let crc=-1;
    for(const n of b)crc=(crc>>>8)^crcTable[(crc^n)&255];
    crc=~crc;
    const fields=[20,0,0,0,33,crc,crc>>>16,b.length,b.length>>>16,b.length,b.length>>>16,file.length,0];
    const h=header(0x4b50,0x0403,...fields);
    data.push(h,file,b);
    dir.push(header(0x4b50,0x0201,20,...fields,0,0,0,0,0,offset,offset>>>16),file);
    offset+=h.length+file.length+b.length;
  }
  const n=files.size,size=dir.reduce((s,x)=>s+x.length,0);
  if(n>=65535||offset+size>=2**32)throw Error('文件过大');
  return new Blob([...data,...dir,header(0x4b50,0x0605,0,0,n,n,size,size>>>16,offset,offset>>>16,0)],
    {type:'application/vnd.openxmlformats-officedocument.wordprocessingml.document'});
}
const ns='http://schemas.openxmlformats.org/',w=ns+'wordprocessingml/2006/main',r=ns+'officeDocument/2006/relationships';
const xml=s=>String(s??'').replace(/[\x00-\x08\x0b-\x0c\x0e-\x1f]/g,'').replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;');
const run=(s,size=24,font='宋体',color='000000',extra='')=>'<w:r><w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="'+font+'"/>'+extra+'<w:color w:val="'+color+'"/><w:sz w:val="'+size+'"/></w:rPr><w:t xml:space="preserve">'+xml(s).replace(/\r?\n/g,'</w:t><w:br/><w:t xml:space="preserve">')+'</w:t></w:r>';
const p=(body,props='')=>'<w:p><w:pPr>'+props+'</w:pPr>'+body+'</w:p>';
const center='<w:jc w:val="center"/>',sup='<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>';
const spacing=(before=0,after=0,line=324)=>'<w:spacing w:before="'+before+'" w:after="'+after+'" w:line="'+line+'" w:lineRule="auto"/>';
const rel=(id,type,target)=>'<Relationship Id="'+id+'" Type="'+r+'/'+type+'" Target="'+target+'"/>';
const rels=body=>'<Relationships xmlns="'+ns+'package/2006/relationships">'+body+'</Relationships>';
function section(body,first=false){
  return '<w:sectPr>'+(body?'<w:footerReference w:type="default" r:id="footer"/>':'')+
    '<w:footnotePr><w:numRestart w:val="eachSect"/></w:footnotePr><w:type w:val="nextPage"/>'+
    '<w:pgSz w:w="8391" w:h="11906"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" w:header="567" w:footer="567" w:gutter="0"/>'+
    (first?'<w:pgNumType w:start="1"/>':'')+'</w:sectPr>';
}
function picture(id,img){
  const k=Math.min(3888000/img.width,5580000/img.height);
  const x=Math.round(k*img.width),y=Math.round(k*img.height);
  return p('<w:r><w:drawing><wp:inline><wp:extent cx="'+x+'" cy="'+y+'"/><wp:docPr id="'+id+'" name="Image '+id+'"/><a:graphic><a:graphicData uri="'+ns+'drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="'+id+'" name="Image"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="img'+id+'"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="'+x+'" cy="'+y+'"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>',center);
}
export async function makeWord({title,author,chapters,bilingual,image,dedication=true}){
  const files=new Map(),notes=new Map(),used=new Set(),body=[],toc=[],foot=[],links=[];
  let sections=0,pics=0,missing=0;
  for(const ch of chapters)for(const b of ch.blocks)if(b.kind==='note')notes.set(b.id,b);
  function text(s,format,skip=null){
    return s.split(/\[\^([^\]]+)\]/g).map((part,i)=>{
      if(i%2===0)return part?format(part):'';
      if(skip?.has(part))return '';
      const note=notes.get(part);
      if(!note)return format('[^'+part+']');
      used.add(part);
      const id=foot.length+1;
      const ref='<w:r>'+sup+'<w:footnoteRef/></w:r>';
      const src=note.text||'', tr=note.translated||'';
      const lines=bilingual&&tr&&src&&tr!==src?[src,tr]:[tr||src];
      foot.push('<w:footnote w:id="'+id+'">'+lines.map((s,j)=>p((j?'':ref)+run(s?' '+s:'',18),spacing(0,0,240))).join('')+'</w:footnote>');
      return '<w:r>'+sup+'<w:footnoteReference w:id="'+id+'"/></w:r>';
    }).join('');
  }
  for(const ch of chapters){
    if(!ch.blocks.some(b=>b.kind!=='note'))continue;
    if(sections)body.push(p('',section(true,sections===1)));
    sections++;
    let firstHeading=true;
    for(const b of ch.blocks){
      if(b.kind==='note')continue;
      if(b.kind==='figure'){
        const img=await image(ch,b);
        if(!img?.width||!img.height)throw Error('插图无法读取 '+b.id);
        const id=++pics,path='media/'+id+'.'+img.ext;
        files.set('word/'+path,img.bytes);
        links.push(rel('img'+id,'image',path));
        body.push(picture(id,img));
      }
      const source=b.text||'',tr=b.translated||'',value=tr||source;
      if(!value)continue;
      if(!tr&&source&&b.kind!=='figure')missing++;
      const heading=b.kind==='heading',quote=b.kind==='quote',caption=['caption','figure'].includes(b.kind);
      const level=Math.max(1,Math.min(3,Number(b.level)||1));
      if(heading&&(level===1||firstHeading)){
        toc.push(p(run(value.replace(/\[\^[^\]]+\]/g,''),22,'宋体','000000','<w:b/>'),spacing(0,0,240)));
        firstHeading=false;
      }
      if(bilingual&&source&&source!==tr&&tr){
        const translatedNotes=new Set(Array.from(tr.matchAll(/\[\^([^\]]+)\]/g),m=>m[1]));
        body.push(p(text(source,s=>run(s,21,'宋体','595959'),translatedNotes),'<w:keepNext/>'+spacing(100,0,300)));
      }
      const size=heading?[0,34,28,24][level]:quote||caption?21:bilingual?23:24;
      const props=heading?'<w:pStyle w:val="Heading'+level+'"/><w:keepNext/>'+spacing([0,280,200,120][level],[0,160,80,40][level]):
        quote?spacing(0,40,300)+'<w:ind w:left="504"/>':caption?spacing(0,60,300)+center:
        spacing()+'<w:ind w:firstLine="'+size*20+'"/>';
      body.push(p(text(value,s=>run(s,size,heading?'黑体':quote?'楷体':'宋体','000000',heading?'<w:b/>':quote?'<w:i/>':'')),props));
    }
  }
  for(const [id,b] of notes)if(!used.has(id)){
    const src=b.text||'', tr=b.translated||'';
    if(!src&&!tr)continue;
    if(bilingual&&tr&&src&&tr!==src)body.push(p(run(src,18,'宋体','595959')));
    body.push(p(run(tr||src,18)));
  }
  const cover=p(run(title,44,'黑体','000000','<w:b/>'),spacing(1800)+center)+p(run(author,28),spacing(720)+center)+
    (dedication===false?'':p(run('献给互联网的广大朋友们\nTo all our friends on the Internet.',19,'宋体','888888'),'<w:framePr w:hAnchor="margin" w:vAnchor="margin" w:xAlign="center" w:yAlign="bottom" w:w="6120"/>'+center))+p('',section(false));
  const contents=toc.length?p(run('目录',36,'黑体'),spacing(0,240))+'<w:sdt><w:sdtPr/><w:sdtContent>'+
    p('<w:r><w:fldChar w:fldCharType="begin" w:dirty="true"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \\o "1-1" \\h \\z \\u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>')+
    toc.join('')+p('<w:r><w:fldChar w:fldCharType="end"/></w:r>')+'</w:sdtContent></w:sdt>'+p('',section(false)):'';
  const parts={
    document:'<w:document xmlns:w="'+w+'" xmlns:r="'+r+'" xmlns:wp="'+ns+'drawingml/2006/wordprocessingDrawing" xmlns:a="'+ns+'drawingml/2006/main" xmlns:pic="'+ns+'drawingml/2006/picture"><w:body>'+cover+contents+body.join('')+section(true,sections<=1)+'</w:body></w:document>',
    styles:'<w:styles xmlns:w="'+w+'">'+[1,2,3].map(i=>'<w:style w:type="paragraph" w:styleId="Heading'+i+'"><w:name w:val="heading '+i+'"/><w:pPr><w:outlineLvl w:val="'+(i-1)+'"/></w:pPr></w:style>').join('')+'</w:styles>',
    settings:'<w:settings xmlns:w="'+w+'"><w:updateFields w:val="true"/></w:settings>',
    footer:'<w:ftr xmlns:w="'+w+'">'+p('<w:fldSimple w:instr="PAGE">'+run('1',18)+'</w:fldSimple>',center)+'</w:ftr>',
    footnotes:'<w:footnotes xmlns:w="'+w+'"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>'+foot.join('')+'</w:footnotes>'
  };
  let types='<Types xmlns="'+ns+'package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpg" ContentType="image/jpeg"/>';
  for(const [key,value] of Object.entries(parts)){
    files.set('word/'+key+'.xml',value);
    types+='<Override PartName="/word/'+key+'.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.'+(key==='document'?'document.main':key)+'+xml"/>';
    if(key!=='document')links.push(rel(key,key,key+'.xml'));
  }
  files.set('[Content_Types].xml',types+'</Types>');
  files.set('_rels/.rels',rels(rel('doc','officeDocument','word/document.xml')));
  files.set('word/_rels/document.xml.rels',rels(links.join('')));
  return {blob:archive(files),missing};
}
