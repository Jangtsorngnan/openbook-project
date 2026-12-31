const {test}=require('node:test');
const assert=require('node:assert/strict');
const vm=require('node:vm');
const fs=require('node:fs');
const script=fs.readFileSync(require('node:path').join(__dirname,'../web/server-transport.js'),'utf8');
const response={status:200,headers:{'content-type':'application/json'},body_b64:Buffer.from('{"books":[]}').toString('base64')};
function load(location,window={},fetch=()=>{throw Error('unexpected network')}) {
  vm.runInNewContext(script,{location,window,fetch,Response,atob,Uint8Array,DOMException});
  return window.OpenBookTransport;
}
test('iOS uses only explicit native route and retains response semantics',async()=>{
  let sent;const api=load({protocol:'openbook-app:',hostname:'reader'},{webkit:{messageHandlers:{openBookRead:{postMessage:async request=>(sent=request,response)}}}});
  assert.deepEqual(await (await api.request('/api/books')).json(),{books:[]});
  assert.equal(sent.method,'GET');assert.equal(sent.path,'/api/books');
  await assert.rejects(api.request('https://example.com/api/books'));
  const body='{"name":"test","url":"https://example.com"}';
  await api.request('/api/libraries',{method:'POST',body});
  assert.equal(sent.body,body);
});
test('Android request replies are correlated; no arbitrary URL fallback',async()=>{
  const handler={postMessage(raw){const request=JSON.parse(raw);this.onmessage({data:JSON.stringify({id:request.id,result:response})})}};
  const api=load({protocol:'https:',hostname:'appassets.androidplatform.net'},{openBookRead:handler});
  assert.deepEqual(await (await api.request('/api/books')).json(),{books:[]});
  await assert.rejects(api.request('//example.com/api/books'));
});
test('ordinary browser preserves fetch request/options',async()=>{
  let called;const fetch=(...args)=>(called=args,Promise.resolve(new Response('x')));
  const api=load({protocol:'https:',hostname:'example.com'},{},fetch);
  const opts={method:'POST',body:'hello'};
  assert.equal(await (await api.request('/api/other',opts)).text(),'x');
  assert.equal(called[1],opts);
});
test('aborted request discards late response and unavailable bridge never networks',async()=>{
  const controller=new AbortController();
  let resolve;const api=load({protocol:'openbook-app:',hostname:'reader'},{webkit:{messageHandlers:{openBookRead:{postMessage:()=>new Promise(r=>resolve=r)}}}});
  const pending=api.request('/api/books',{signal:controller.signal});
  controller.abort(); await assert.rejects(pending,{name:'AbortError'});resolve(response);
  await assert.rejects(load({protocol:'openbook-app:',hostname:'reader'}).request('/api/books'));
});
