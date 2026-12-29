const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const path=require('node:path');
const src=fs.readFileSync(path.join(__dirname,'../web/reader.js'),'utf8');
const html=fs.readFileSync(path.join(__dirname,'../web/index.html'),'utf8');
const extract=(from,to)=>src.slice(src.indexOf(from),src.indexOf(to));

test('layout controls and editable versions have separate destinations',()=>{
  const book=html.match(/<dialog id="settings-dialog"[^>]*>([\s\S]*?)<\/dialog>/)[1];
  const global=html.match(/<dialog id="preferences">([\s\S]*?)<\/dialog>/)[1];
  for(const id of ['set-language','set-base','set-reference']){
    assert.ok(book.includes(`id="${id}"`));
    assert.ok(!global.includes(`id="${id}"`));
  }
  for(const id of ['set-font','set-ws-font','fontSize','numbers','set-target','refAuto']){
    assert.ok(global.includes(`id="${id}"`));
    assert.ok(!book.includes(`id="${id}"`));
  }
  assert.ok(!html.includes('id="set-cycle"'));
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
  const zh='因此，我希望读者能从这本书中学到方法，独立探索后面的内容。';
  const en='My hope, therefore, is that students can learn from this book and explore the following chapters on their own.';
  const {hint}=scope.map(zh,en,0,8,false);
  assert.ok(en.slice(hint.start,hint.end).startsWith('My hope'));
  assert.ok(hint.end<en.indexOf('explore'));
  assert.ok(scope.map(en,zh,3,7,true).hint.start===0);
  assert.ok(!scope.map(zh,en,0,zh.length,false).hint);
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

test('language groups use metadata only, distinguish empty and legacy editions',()=>{
  const scope=vm.createContext({});vm.runInContext(src.slice(src.indexOf('const BookLanguages='),src.indexOf('const Reader='))+';globalThis.L=BookLanguages;',scope);
  const L=scope.L,book={source_language:'en',translation_languages:['zh','ja','de','zh'],editions:['V1','V2','V3','V4','V5'],edition_languages:{V1:'zh',V2:'zh',V3:'ja',V4:'fr'}};
  assert.equal(L.cardText(book).text,'原 英 · 译 中 德');assert.equal(L.cardText(book).extra,1);
  assert.equal(L.cardText({...book,edition:'V3'}).text,'原 英 · 译 中 日');
  assert.equal(L.cardText({...book,edition:'V1'},2,'ja').text,'原 英 · 译 日 中');
  assert.equal(L.cardText(book,2,'fr').text,'原 英 · 译 中 德');
  assert.equal(L.cardText({source_language:'en',translation_languages:['zh-hant','zh','de']},2,'zh-hant').text,'原 英 · 译 繁中 德');
  assert.equal(L.cardText({source_language:'en',translation_languages:['zh-hant','de']},2,'zh-cn').text,'原 英 · 译 繁中 德');
  assert.equal(L.cardText(book,Infinity).text,'原 英 · 译 中 德 日');assert.ok(!L.cardText(book,Infinity).text.includes('法'));
  assert.equal(L.cardText({source_language:'zh',translation_languages:['zh']}).text,'原/译 中');
  assert.equal(L.cardText({source_language:'en',edition_languages:{V1:'zh'},editions:['V1']}).text,'原 英');
  assert.equal(L.cardText({source_language:'unknown',edition:'V1',count:2}).text,'');
  assert.equal(L.cardText({source_language:'English',translation_languages:['中文']}).text,'原 英 · 译 中');
  const groups=L.groups(book);assert.deepEqual(Array.from(groups.get('zh')),['V1','V2']);assert.deepEqual(Array.from(groups.get('fr')),['V4']);assert.deepEqual(Array.from(groups.get('')),['V5']);
  assert.ok(L.matches(book,'en'));assert.ok(L.matches(book,'ja'));assert.ok(!L.matches(book,'fr'));assert.ok(!L.matches({},'en'));assert.ok(L.matches({},''));
  assert.ok(L.sameLanguage(book,'V1','V2'));assert.ok(!L.sameLanguage(book,'V1','V3'));assert.ok(!L.sameLanguage(book,'V1','V5'));assert.ok(L.sameLanguage(book,'V1','我的稿'));
});
