const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const path=require('node:path');
const web=file=>fs.readFileSync(path.join(__dirname,'../web',file),'utf8');

test('shelf prefers title and author, including matches beyond twelve tags',()=>{
  const src=web('app.js'),ctx={privateTags:()=>[]};
  vm.runInNewContext(src.slice(src.indexOf('const normalizeTerm'),src.indexOf('function privateTags'))+
    src.slice(src.indexOf('const relatedTerms'),src.indexOf('let searchTimer'))+
    src.slice(src.indexOf('function bookRank'),src.indexOf('function syncLanguageFilter')),ctx);
  const book={title:'山',author:'甲',public_tags:[...Array(14).fill('地理'),'旅行']};
  assert.ok(ctx.shelfMatcher('甲 旅行','all')(book));
  assert.ok(ctx.shelfMatcher('想看艺术，学画','all')({title:'艺术与插画'}));
  ctx.privateTags=()=>{throw Error('unrelated private tags read')};
  assert.ok(ctx.shelfMatcher('甲','author')(book));
  assert.ok(!ctx.shelfMatcher('甲','title')(book));
  assert.ok(ctx.bookRank(book,'山')<ctx.bookRank(book,'旅行'));
});

test('literal bilingual search, pagination, edition, chapter jump and cache',async()=>{
  const src=web('reader.js'),nodes={},calls=[];
  const $=id=>nodes[id]??={open:true,children:[],append(...items){this.children.push(...items)},close(){this.open=false},remove(){}};
  const current={code:'C001',blocks:[{id:'A',text:'a+b',translated:'A+B'}]};
  const ctx={$,asReader:()=>true,location:{},url:(b,c,origin)=>'#/read/'+b+'/'+c+'/~'+origin,
    state:{current,chapters:[current,{code:'C002',blocks:[]}],book:{id:'demo',edition:'V3',local:true,readOrigin:'private'}},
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
  assert.equal(ctx.location.hash,'#/read/demo/C002/~private/P0');
});

test('workbench search includes saved drafts and selected target in unloaded chapters only where relevant',async()=>{
  const src=web('reader.js'),nodes={};
  const $=id=>nodes[id]??={open:true,append(){},remove(){}};
  const current={code:'C001',blocks:[{id:'P1',translated:'published A'}],workMap:{P1:'live edit'}};
  let reading=false;
  const ctx={$,asReader:()=>reading,drafts:[
    {chapter:'C001',id:'P1',text:'superseded edit'},
    {chapter:'C002',id:'P1',text:'saved edit'},
    {chapter:'C002',id:'P2',text:''}],
    state:{current,chapters:[current,{code:'C002',blocks:[],workMap:{}}],book:{id:'demo',local:true,edition:'V1'},target:'V2'},
    document:{createElement:()=>({append(){},remove(){}}),addEventListener(){}},
    api:async()=>[{id:'P1',translated:'published B',versions:{V2:'target B'}},
      {id:'P2',translated:'cleared line'},{id:'P3',translated:'published C',versions:{V2:'target C'}},
      {id:'P4',text:'source line',translated:'fallback line'}]};
  vm.runInNewContext(src.slice(src.indexOf('  function requestChapter'),src.indexOf('  async function loadReader')),ctx);
  const count=async (query,n)=>{await ctx.searchBook(0,query);assert.equal($('#find-count').textContent,n+' 条结果',query)};
  for(const word of ['live edit','saved edit','target C','source line','fallback line']) await count(word,1);
  for(const word of ['superseded edit','cleared line','published B','target B','published C']) await count(word,0);
  reading=true;
  for(const word of ['published A','published B','cleared line','published C']) await count(word,1);
  for(const word of ['live edit','saved edit','target C']) await count(word,0);
});
