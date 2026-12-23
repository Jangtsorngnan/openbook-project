const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const path=require('node:path');
const src=fs.readFileSync(path.join(__dirname,'../web/reader.js'),'utf8');
const html=fs.readFileSync(path.join(__dirname,'../web/index.html'),'utf8');
const extract=(from,to)=>src.slice(src.indexOf(from),src.indexOf(to));

test('layout controls and editable versions have separate destinations',()=>{
  const book=html.match(/<dialog id="settings-dialog">([\s\S]*?)<\/dialog>/)[1];
  const global=html.match(/<dialog id="preferences">([\s\S]*?)<\/dialog>/)[1];
  for(const id of ['set-base','set-target','set-cycle','set-ref-attach']){
    assert.ok(book.includes(`id="${id}"`));
    assert.ok(!global.includes(`id="${id}"`));
  }
  for(const id of ['set-font','set-ws-font','fontSize','numbers']){
    assert.ok(global.includes(`id="${id}"`));
    assert.ok(!book.includes(`id="${id}"`));
  }
});

test('legacy layout migrates while version settings do not leak between equally named editions',()=>{
  const storage=new Map([
    ['A@V1',{base:'V1',target:'我的甲稿',fontSize:21,switchButtons:['current','V2'],refMode:'V2'}],
    ['B@V1',{base:'V1',target:'我的乙稿',fontSize:16}],
  ]);
  const state={book:{path:'A@V1'},versions:['V1','V2'],settingsReady:true};
  const scope=vm.createContext({state,KEY:{settings:'global',bookSettings:x=>x},
    readJSON:k=>storage.get(k),writeJSON:(k,v)=>storage.set(k,v)});
  vm.runInContext(extract('  function splitSettings','  function suggestTarget'),scope);
  assert.equal(scope.readSettings().fontSize,21);
  assert.deepEqual(scope.readSettings().switchButtons,['current','V2']);
  assert.equal(storage.get('global').switchButtons,undefined);
  Object.assign(state,{fontSize:21,base:'V1',target:'我的甲稿',switchButtons:['current','V2'],refMode:'V2'});
  scope.persistSettings();
  state.book.path='B@V1';
  let settings=scope.readSettings();
  assert.equal(settings.fontSize,21);
  assert.equal(settings.target,'我的乙稿');
  assert.equal(settings.switchButtons,undefined);
  assert.equal(settings.refMode,undefined);
  storage.set('global',{fontSize:19,switchButtons:['V2'],refAttach:'V2',refMode:'V2'});
  settings=scope.readSettings();
  assert.equal(settings.fontSize,19);
  assert.equal(settings.switchButtons,undefined);
  assert.equal(settings.refAttach,undefined);
});

test('equal counts and clause partition guesses never produce a false exact marker',()=>{
  const scope=vm.createContext({});
  vm.runInContext(extract('  const sentenceMap =','  function fragSerializedLength')+'\nglobalThis.map=sentenceMap;',scope);
  const approx=(source,target,near)=>assert.ok(scope.map(source,target,0,near,true).spans.every(s=>s.mode==='approx'));
  approx('甲，乙。丙。','甲。乙，丙。',1);
  approx('甲，乙。丙。','甲。乙。丙。',2);
  approx('谁在那里？没人回答。','有人敲门？我出去了。',1);
  const a='Through 1732 we waited.',b='直到 1732 年我们都在等。';
  assert.deepEqual(Array.from(scope.map(a,b,0,a.length,true).spans,s=>s.mode),['exact']);
});

test('reader settings has a labelled gear and preserves the existing dialog trigger',()=>{
  const trigger=html.match(/<button[^>]*id="size"[^>]*>([\s\S]*?)<\/button>/)[0];
  assert.match(trigger,/aria-label="阅读设置"/);
  assert.match(trigger,/aria-haspopup="dialog"/);
  assert.match(trigger,/<svg[\s\S]*<circle/);
  assert.doesNotMatch(trigger,/>Aa</);
  assert.match(src,/\$\('#size'\)\.onclick=\(\)=>\{[\s\S]*?\$\('#preferences'\)\.showModal\(\)/);
});
