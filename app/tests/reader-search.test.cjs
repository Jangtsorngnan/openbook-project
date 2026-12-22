const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const path=require('node:path');
const web=file=>fs.readFileSync(path.join(__dirname,'../web',file),'utf8');

test('shelf prefers title and author, including matches beyond twelve tags',()=>{
  const src=web('app.js'),ctx={privateTags:()=>[]};
  vm.runInNewContext(src.slice(src.indexOf('const normalizeTerm'),src.indexOf('function privateTags'))+
    src.slice(src.indexOf('const relatedTerms'),src.indexOf('let searchTimer'))+
    src.slice(src.indexOf('function bookRank'),src.indexOf('function drawShelf')),ctx);
  const book={title:'山',author:'甲',public_tags:[...Array(14).fill('地理'),'旅行']};
  assert.ok(ctx.matchesBook(book,'甲 旅行'));
  assert.ok(ctx.bookRank(book,'山')<ctx.bookRank(book,'旅行'));
});

test('literal bilingual search, pagination, edition, chapter jump and cache',async()=>{
  const src=web('reader.js'),nodes={},calls=[];
  const $=id=>nodes[id]??={open:true,children:[],append(...items){this.children.push(...items)},close(){this.open=false},remove(){}};
  const current={code:'C001',blocks:[{id:'A',text:'a+b',translated:'A+B'}]};
  const ctx={$,asReader:()=>true,location:{},url:(b,c)=>'#/read/'+b+'/'+c,
    state:{current,chapters:[current,{code:'C002',blocks:[]}],book:{id:'demo',edition:'V3',local:true}},
    document:{createElement:()=>({append(){},remove(){}}),addEventListener(){}},
    api:async route=>{calls.push(route);return Array.from({length:50},(_,i)=>({id:'P'+i,text:'a+b'}))}};
  vm.runInNewContext(src.slice(src.indexOf('  function requestChapter'),src.indexOf('  async function loadReader')),ctx);
  await ctx.searchBook(0,'a+b');
  assert.equal($('#find-count').textContent,'52 条结果');
  const items=$('#find-results').children;
  assert.equal(items.length,41);
  items.pop().onclick();
  assert.equal(items.length,52);
  await ctx.searchBook(0,'[');
  assert.equal($('#find-count').textContent,'0 条结果');
  assert.deepEqual(calls,['book/demo/chapter/C002?edition=V3']);
  items[2].onclick();
  assert.equal(ctx.location.hash,'#/read/demo/C002/P0');
});
