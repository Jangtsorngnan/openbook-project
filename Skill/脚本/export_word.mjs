// Node 22.12+. No npm packages. Usage: node export_word.mjs BOOK V3 OUT.docx [--parallel] [--no-dedication]
import {readFile,writeFile,realpath,readdir} from 'node:fs/promises';
import {join,relative,resolve,isAbsolute} from 'node:path';
import {makeWord} from '../../app/web/word.js';

async function main(){
  const [book,edition,out,...flags]=process.argv.slice(2);
  if(!out?.toLowerCase().endsWith('.docx')||!/^[-\p{L}\p{N}_][-. \p{L}\p{N}_]*$/u.test(edition)||flags.some(flag=>!['--parallel','--no-dedication'].includes(flag)))
    throw Error('node export_word.mjs 书目录 V3 输出.docx [--parallel] [--no-dedication]');
  const root=await realpath(book),data=join(root,'数据');
  async function inside(base,file){
    const path=await realpath(file),rel=relative(base,path);
    if(isAbsolute(rel)||rel.startsWith('..'))throw Error('路径越界 '+file);
    return path;
  }
  const json=async file=>JSON.parse((await readFile(await inside(data,file),'utf8')).replace(/^\uFEFF/,''));
  const info=await json(join(data,'项目.json'));
  const dirs=async dir=>(await readdir(dir,{withFileTypes:true})).filter(e=>e.isDirectory()).map(e=>e.name);
  const roots=await dirs(data), matches=[];
  if(roots.includes('译文'))for(const lang of await dirs(join(data,'译文'))){
    const parent=join(data,'译文',lang);
    if((await dirs(parent)).includes(edition))matches.push(join(parent,edition));
  }
  if(matches.length!==1)throw Error('找不到版次或版次 ID 重复 '+edition);
  const chapters=[];
  for(const file of (await readdir(join(data,'原文'))).filter(f=>f.endsWith('.json')).sort((a,b)=>a.localeCompare(b,'en',{numeric:true}))){
    const doc=await json(join(data,'原文',file)),tr=await json(join(matches[0],file));
    const blocks=(doc.blocks||doc).map(b=>{
      if(!b.text&&b.texts)throw Error('请先确认原文 '+b.id);
      return {...b,translated:tr[b.id]??''};
    });
    chapters.push({blocks,order:doc.order});
  }
  if(!chapters.length)throw Error('没有章节');
  if(chapters.every(c=>Number.isFinite(c.order)))chapters.sort((a,b)=>a.order-b.order);
  async function image(ch,b){
    const bytes=await readFile(await inside(join(data,'资源'),resolve(root,b.asset)));
    if(bytes.readUInt32BE(0)===0x89504e47)return {bytes,ext:'png',width:bytes.readUInt32BE(16),height:bytes.readUInt32BE(20)};
    if(bytes.readUInt16BE(0)===0xffd8){
      for(let i=2;i+9<bytes.length&&bytes[i]===255;){
        const marker=bytes[i+1];
        if(marker>=192&&marker<=195)return {bytes,ext:'jpg',width:bytes.readUInt16BE(i+7),height:bytes.readUInt16BE(i+5)};
        i+=2+bytes.readUInt16BE(i+2);
      }
    }
    throw Error('请用 PNG、JPEG 或工作台导出 '+b.id);
  }
  const result=await makeWord({...info,chapters,image,bilingual:flags.includes('--parallel'),dedication:!flags.includes('--no-dedication')});
  if(result.missing)throw Error(result.missing+' 处缺译，未写入成品');
  await writeFile(out,new Uint8Array(await result.blob.arrayBuffer()),{flag:'wx'});
}
main().catch(e=>{console.error(e.message);process.exitCode=1});
