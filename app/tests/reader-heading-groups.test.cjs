const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync(require('node:path').join(__dirname,'../web/reader.js'),'utf8');
const heading=(id,level,text='Section',translated)=>({id,kind:'heading',level,text,translated});
const body={id:'body',kind:'paragraph',text:'Independent content.'};
function helpers(){
  const document={createElement:tag=>({tag,attributes:{},dataset:{},children:[],setAttribute(k,v){this.attributes[k]=v;},appendChild(x){this.children.push(x);}})};
  const env=vm.createContext({document});
  vm.runInContext(source.slice(source.indexOf('  const PART_CN'),source.indexOf('  function deriveTitle'))+
    source.slice(source.indexOf('  function readingGroup'),source.indexOf('  function renderReading')),env);
  return env;
}
test('part number plus title becomes one noninteractive label before the actual chapter',()=>{
  const {readingGroup,readGroupLabel}=helpers();
  const blocks=[heading('part',1,'I','I'),heading('desc',2,'Part title','分部标题'),heading('chapter',1,'1 Chapter','第一章'),heading('section',2),body];
  assert.equal(readingGroup(blocks,0),2);
  assert.equal(readingGroup(blocks,2),0);
  assert.equal(readingGroup(blocks,3),0);
  const row=readGroupLabel(blocks[0],blocks[1],false);
  assert.equal(row.tag,'div');
  assert.equal(row.attributes.role,'heading');
  assert.equal(row.dataset.id,'part');
  assert.equal(row.dataset.groupAlias,'desc');
  assert.equal(row.children[0].textContent,'第一部分　分部标题');
  assert.equal(readGroupLabel(blocks[0],blocks[1],true).children[0].textContent,'I　Part title');
  assert.equal(row.onclick,undefined);
  assert.equal(row.tabIndex,undefined);
});
test('nested or older equal-level heading-only sections are labels, but real content and chapter roots still work',()=>{
  const {readingGroup}=helpers();
  assert.equal(readingGroup([heading('section',2),heading('child',3),body],0),1);
  assert.equal(readingGroup([heading('section',2),heading('child',2),body],0),1);
  for(const kind of ['paragraph','quote','figure','list','table','caption','note','gap']){
    assert.equal(readingGroup([heading('section',2),{...body,kind},heading('child',3)],0),0);
  }
  assert.equal(readingGroup([heading('chapter',1),heading('section',2),body],0),0);
  assert.equal(readingGroup([heading('section',2),heading('chapter',1),body],0),0);
  assert.equal(readingGroup([heading('part',1,'I'),heading('title',2),body,heading('chapter',1,'1 Chapter')],0),0);
});
