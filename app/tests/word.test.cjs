const test=require('node:test'),assert=require('node:assert/strict');

test('Word export uses the current translation, bilingual notes and real chapter sections',async()=>{
  const {makeWord}=await import('../web/word.js');
  const chapters=[{blocks:[
    {id:'h',kind:'heading',level:1,text:'Title',translated:'章名'},
    {id:'p',kind:'paragraph',text:'Source & text[^n]',translated:'现稿 <甲>[^n]'},
  ]},{blocks:[{id:'n',kind:'note',text:'Note',translated:'原注'}]}];
  for(const bilingual of [false,true]){
    const {blob,missing}=await makeWord({title:'Test',chapters,bilingual});
    const xml=await blob.text();
    assert.equal(missing,0);
    assert.match(xml,/献给互联网的广大朋友们<\/w:t><w:br\/><w:t xml:space="preserve">To all our friends on the Internet\./);
    assert.match(xml,/w:framePr[^>]*w:yAlign="bottom"/);
    assert.ok(xml.includes('现稿 &lt;甲&gt;'));
    assert.equal(xml.includes('Source &amp; text'),bilingual);
    assert.equal(xml.includes(' Note'),bilingual);
    assert.match(xml,/w:footnoteReference w:id="1"/);
    assert.match(xml,/w:footnote w:id="1"/);
    assert.match(xml,/eachSect/);
    assert.match(xml,/w:pgNumType w:start="1"/);
  }
});

test('Word dedication is omitted only by explicit opt-out',async()=>{
  const {makeWord}=await import('../web/word.js');
  const {blob}=await makeWord({title:'Test',chapters:[],dedication:false});
  const xml=await blob.text();
  assert.ok(!xml.includes('献给互联网的广大朋友们'));
  assert.ok(!xml.includes('To all our friends on the Internet.'));
  assert.ok(!xml.includes('w:framePr'));
  assert.match(xml,/w:sectPr/);
});

test('Word export tolerates empty or missing note text',async()=>{
  const {makeWord}=await import('../web/word.js');
  const chapters=[{blocks:[
    {id:'p',kind:'paragraph',text:'Body[^n1][^n2]',translated:'正文[^n1][^n2]'},
    {id:'n1',kind:'note',text:'',translated:'译者补注'},
    {id:'n2',kind:'note'},
    {id:'n3',kind:'note',text:''},
  ]}];
  for(const bilingual of [false,true]){
    const {blob}=await makeWord({title:'Test',chapters,bilingual});
    const xml=await blob.text();
    assert.ok(!xml.includes('undefined'));
    assert.ok(xml.includes('译者补注'));
  }
});

test('bilingual exports keep source-only footnotes in place and avoid duplicate shared notes',async()=>{
  const {makeWord}=await import('../web/word.js');
  const chapters=[{blocks:[
    {id:'p',kind:'paragraph',text:'Start[^a] end[^b]',translated:'译文[^b]'},
    {id:'a',kind:'note',text:'One',translated:'One'},
    {id:'b',kind:'note',text:'Two',translated:'二'}
  ]}];
  const {blob}=await makeWord({title:'Test',chapters,bilingual:true});
  const xml=await blob.text();
  assert.equal(xml.match(/w:footnoteReference /g).length,2);
  assert.equal(xml.match(/ One</g).length,1);
  assert.ok(xml.indexOf('w:footnoteReference')<xml.indexOf('译文'));
});
