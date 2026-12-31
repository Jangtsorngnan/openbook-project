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
  // An inflected name guides ordering even when clause counts match, never certainty.
  const de='Tugendhats Theorie. First, second.',cn='Tugendhat 的理论。第一。第二。';
  approx(de,cn,5);
  assert.equal(scope.map(cn,de,5,0,false).spans[0].mode,'approx');
  assert.equal(scope.map(de.replace('Theorie','Theorie 1732'),cn.replace('理论','理论 1732'),0,5,true).spans[0].mode,'exact');
  const a='Through 1732 we waited.',b='直到 1732 年我们都在等。';
  assert.deepEqual(Array.from(scope.map(a,b,0,a.length,true).spans,s=>s.mode),['exact']);

  // 1-to-2 sub-sentence hint projects against its own window slice rather than the whole source sentence.
  const enSplit='First clause, which explains the principle, and second clause that shows the consequence.';
  const zhSplit='第一个分句解释了这项原则。第二个分句展示了相应的后果。';
  const secPos=enSplit.indexOf('second clause');
  const secHit=scope.map(enSplit,zhSplit,secPos,secPos+13,true);
  assert.equal(secHit.spans.length,1);
  assert.ok(zhSplit.slice(secHit.hint.start,secHit.hint.end).includes('分句'));
  assert.ok(secHit.hint.start<zhSplit.indexOf('展示'));
  const prinPos=enSplit.indexOf('principle');
  const prinHit=scope.map(enSplit,zhSplit,prinPos,prinPos+9,true);
  assert.equal(prinHit.spans.length,1);
  assert.ok(zhSplit.slice(prinHit.hint.start,prinHit.hint.end).includes('原则'));

  // 1-to-1 whole sentence before a trailing footnote must not emit a bogus partial hint.
  const enNote='Freedom is essential for human dignity.[^C001-N001]';
  const zhNote='自由对人的尊严至关重要。[^C001-N001]';
  assert.equal(scope.map(zhNote,enNote,0,zhNote.indexOf('[^'),false).hint,null);
});

test('selection boundary trimming and footnote offset length keep single-paragraph highlights intact',()=>{
  const mkText=(value,parent)=>{
    const t={nodeType:3,nodeValue:value,parentElement:parent};
    parent.childNodes.push(t);
    return t;
  };
  const mkEl=(tag,cls,parent,extra={})=>{
    const el={
      nodeType:1,tagName:tag.toUpperCase(),className:cls,parentElement:parent,childNodes:[],
      dataset:extra.dataset||{},
      get textContent(){return this.childNodes.map(c=>c.nodeType===3?c.nodeValue:c.textContent).join('');},
      closest(sel){
        const tokens=sel.split(',').map(s=>s.trim());
        for(let cur=this;cur;cur=cur.parentElement){
          for(const tok of tokens){
            if(tok.startsWith('.')&&cur.className.split(/\s+/).includes(tok.slice(1)))return cur;
            if(tok.startsWith('#')&&cur.id===tok.slice(1))return cur;
          }
        }
        return null;
      },
      ...extra,
    };
    if(parent)parent.childNodes.push(el);
    return el;
  };
  const root=mkEl('div','',null,{id:'content'});
  const p0=mkEl('p','blk',root),t0=mkText('Prev para.',p0);
  const p1=mkEl('p','blk',root),t1=mkText('Active para.',p1);
  const p2=mkEl('p','blk',root),t2=mkText('Next para.',p2);

  const flat=[];
  const collect=n=>{flat.push(n);if(n.childNodes)for(const c of n.childNodes)collect(c);};
  collect(root);
  const idxOf=n=>flat.indexOf(n);

  function makeRange(sc,so,ec,eo){
    const r={
      startContainer:sc,startOffset:so,endContainer:ec,endOffset:eo,
      collapsed:sc===ec&&so===eo,
      commonAncestorContainer:sc===ec?sc:root,
      setStart(n,o){this.startContainer=n;this.startOffset=o;},
      setEnd(n,o){this.endContainer=n;this.endOffset=o;},
      setStartBefore(n){this.startContainer=n.parentElement;this.startOffset=n.parentElement.childNodes.indexOf(n);},
      setEndAfter(n){this.endContainer=n.parentElement;this.endOffset=n.parentElement.childNodes.indexOf(n)+1;},
      intersectsNode(n){
        const si=idxOf(sc),ei=idxOf(ec),ni=idxOf(n);
        if(n===root)return true;
        if(n.nodeType===3){
          if(n===sc)return so<n.nodeValue.length;
          if(n===ec)return eo>0;
          return ni>si&&ni<ei;
        }
        return n.childNodes.some(c=>this.intersectsNode(c));
      },
    };
    return r;
  }

  const scope=vm.createContext({
    Node:{DOCUMENT_POSITION_PRECEDING:2},
    document:{createRange:()=>makeRange(root,0,root,0)},
  });
  vm.runInContext(
    extract('  function fragSerializedLength','  function contextForSelection')+
    '\nglobalThis.fragLen=fragSerializedLength;globalThis.trim=trimRangeToContent;globalThis.isBack=isSelectionBackward;',
    scope,
  );

  // Drag to end of p1 spilling into p2 at offset 0 trims back to p1.
  const fwdSpill=scope.trim(makeRange(t1,2,t2,0));
  assert.equal(fwdSpill.startContainer,t1);
  assert.equal(fwdSpill.startOffset,2);
  assert.equal(fwdSpill.endContainer,t1);
  assert.equal(fwdSpill.endOffset,t1.nodeValue.length);

  // Reverse drag past start of p1 touching end of p0 trims back to p1.
  const backSpill=scope.trim(makeRange(t0,t0.nodeValue.length,t1,6));
  assert.equal(backSpill.startContainer,t1);
  assert.equal(backSpill.startOffset,0);
  assert.equal(backSpill.endContainer,t1);
  assert.equal(backSpill.endOffset,6);

  // Genuine cross-paragraph selection stays across p1 and p2.
  const cross=scope.trim(makeRange(t1,2,t2,4));
  assert.equal(cross.startContainer,t1);
  assert.equal(cross.endContainer,t2);

  // Empty cloned data-raw wrapper contributes 0 length; non-empty contributes raw length.
  const fragEmpty={childNodes:[mkEl('span','fnref',null,{dataset:{raw:'[^C001-N1]'}})]};
  assert.equal(scope.fragLen(fragEmpty),0);
  const fullFn=mkEl('span','fnref',null,{dataset:{raw:'[^C001-N1]'}});
  mkText('注',fullFn);
  assert.equal(scope.fragLen({childNodes:[fullFn]}),10);

  // Selection direction across same and different nodes.
  assert.equal(scope.isBack({anchorNode:t1,anchorOffset:8,focusNode:t1,focusOffset:2}),true);
  assert.equal(scope.isBack({anchorNode:t1,anchorOffset:2,focusNode:t1,focusOffset:8}),false);
  assert.equal(scope.isBack({
    anchorNode:{compareDocumentPosition:()=>2},anchorOffset:0,
    focusNode:{},focusOffset:0,
  }),true);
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

test('dragging across unequal sentences keeps the stationary hint edge fixed',()=>{
  const scope=vm.createContext({});
  vm.runInContext(extract('  const sentenceMap =','  function fragSerializedLength')+';globalThis.map=sentenceMap;',scope);
  const a='one two ok. Second sentence with many words.';
  const b='First sentence has a surprisingly large number of words. Short but still four words long.';
  const first=scope.map(a,b,5,10,true).hint;
  let end=first.end;
  for(let i=11;i<=24;i++){
    const {hint}=scope.map(a,b,5,i,true);
    assert.equal(hint.start,first.start);
    assert.ok(hint.end>=end);
    assert.deepEqual(scope.map(a,b,i,5,true).hint,hint);
    end=hint.end;
  }
  assert.ok(end>b.indexOf('Short'));
});
