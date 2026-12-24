const test=require('node:test'), assert=require('node:assert/strict'), fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const source=fs.readFileSync(path.join(__dirname,'../web/reader.js'),'utf8').split('  async function loadReader(')[0].split('  function renderBibliography(').pop();
class Element{
  constructor(){this.children=[];this.dataset={};this.open=false;this.hidden=false;this.textContent=''}
  append(node){this.children.push(node)}
  replaceChildren(){this.children=[]}
  get childElementCount(){return this.children.length}
  text(){return this.textContent+this.children.map(child=>child.text()).join(' ')}
}
test('detail is optional, edition-scoped, escaped as text, and separates ISBNs',()=>{
  const details=new Element(),body=new Element();
  const render=vm.runInNewContext('function renderBibliography('+source+';renderBibliography',{
    URL,$:id=>id==='#book-bibliography'?details:body,document:{createElement:()=>new Element()}
  });
  const meta={id:'book',edition:'V1',description:'<img src=x onerror=alert(1)>',isbn:'9780306406157',
    source_edition:{title:'Source',isbn:'978-0-306-40615-7',source_url:'http://192.168.1.1/secret',private:'secret'},
    edition_metadata:{V1:{description:'Chinese',isbn:'bad'},JA:{description:'Japanese'}},
    reference_editions:[{title:'Reference',isbn:'0306406152',language:'德语'},{description:'oversize'.repeat(300),source_url:'https://example.org:8443/private'},{source_url:'https://@example.org/private'},{source_url:'https://test.onion/private'},{source_url:'https://example.org/?private'}]};
  render(meta);
  assert.equal(details.hidden,false);
  assert.equal(details.open,false);
  assert.match(body.text(),/原文底本.*ISBN：9780306406157/);
  assert.match(body.text(),/参考版本.*ISBN：0306406152/);
  assert.match(body.text(),/语言：de/);
  assert.doesNotMatch(body.text(),/oversize|private/);
  assert.match(body.text(),/<img src=x onerror=alert\(1\)>/);
  assert.match(body.text(),/当前译本 Chinese/);
  assert.doesNotMatch(body.text(),/Japanese|secret|ISBN：bad/);
  details.open=true;render(meta);assert.equal(details.open,true);
  render({...meta,edition:'JA'});
  assert.equal(details.open,false);
  assert.match(body.text(),/当前译本 Japanese/);
  assert.doesNotMatch(body.text(),/Chinese/);
  render({id:'legacy',edition:'V1',isbn:'9780306406157'});
  assert.equal(details.hidden,true);
});
