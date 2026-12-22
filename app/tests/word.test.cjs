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
    assert.ok(xml.includes('现稿 &lt;甲&gt;'));
    assert.equal(xml.includes('Source &amp; text'),bilingual);
    assert.equal(xml.includes(' Note'),bilingual);
    assert.match(xml,/w:footnoteReference w:id="1"/);
    assert.match(xml,/w:footnote w:id="1"/);
    assert.match(xml,/eachSect/);
    assert.match(xml,/w:pgNumType w:start="1"/);
  }
});
