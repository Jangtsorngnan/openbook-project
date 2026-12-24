"""Real Chromium IndexedDB private-library regression (no external network)."""
import base64, hashlib, io, json, os, zipfile
from pathlib import Path
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from threading import Thread
from playwright.sync_api import sync_playwright

web=Path(__file__).resolve().parents[1]/'web'
root='测试书/'
files={'数据/项目.json':json.dumps({'title':'私人示例','author':'作者','edition':'V1','source_language':'en','target_language':'zh'}).encode(),'数据/原文/C001.json':b'[{"id":"p1","kind":"paragraph","text":"Hello"}]','数据/V1/C001.json':b'{"p1":"hello"}'}
manifest={'schema':1,'id':'book','bytes':sum(map(len,files.values())),'edition':'V1','chapters':['C001'],'files':[{'path':p,'bytes':len(b),'sha256':hashlib.sha256(b).hexdigest()} for p,b in files.items()]}

def archive(bad=False):
    buffer=io.BytesIO()
    with zipfile.ZipFile(buffer,'w',zipfile.ZIP_DEFLATED) as z:
        for p,b in files.items():z.writestr(root+p,b+b' ' if bad and 'V1' in p else b)
        z.writestr(root+'manifest.json',json.dumps(manifest,ensure_ascii=False))
    return base64.b64encode(buffer.getvalue()).decode()

class Handler(SimpleHTTPRequestHandler):
    def __init__(self,*a,**k):super().__init__(*a,directory=web,**k)
    def log_message(self,*a):pass

server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
Thread(target=server.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{server.server_port}'
with sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get('OPENBOOK_TEST_CHROMIUM') or os.environ.get('OPENBOOK_CHROMIUM','/usr/bin/chromium'),args=['--no-sandbox'])
    context=browser.new_context();page=context.new_page();requests=[]
    page.on('request',lambda r:requests.append((r.method,r.url)));page.goto(url+'/icon.svg')
    # Use actual web origin and IndexedDB, without loading app or route globals.
    page.goto(url+'/browser-library.js')
    result=page.evaluate('''async ({good,bad})=>{
      const {openBrowserLibrary}=await import('/browser-library.js');
      const lib=await openBrowserLibrary(),check=(v)=>{if(!v)throw Error('assertion')};
      const zip=s=>new File([Uint8Array.from(atob(s),c=>c.charCodeAt(0))],'book.zip');
      const [id]=await lib.importFiles([zip(good)]);check((await lib.books()).length===1);check((await lib.book(id)).summary.title==='私人示例');
      let failed=false;try{await lib.importFiles([zip(bad)])}catch{failed=true}check(failed);check((await lib.books()).length===1);
      check((await lib.importFiles([zip(good)]))[0]===id);
      const source=await lib.addSubscription('test','https://books.example/catalog.json');check((await lib.addSubscription('test','https://books.example/catalog.json')).id===source.id);check((await lib.subscriptions()).length===1);check(/^[a-f0-9]{64}$/.test(source.id));
      const git=await lib.addSubscription('Git','https://github.com/OWNER/Project.git');check(git.url==='https://raw.githubusercontent.com/owner/project/main/catalog.json');check((await lib.addSubscription('Git','https://raw.githubusercontent.com/Owner/Project/main/catalog.json')).id===git.id);await lib.removeSubscription(git.id);
      let badSource=false;try{await lib.addSubscription('bad','https://example.test/catalog.json?private=key')}catch{badSource=true}check(badSource);
      const raw=await lib.readBytes(id,'数据/原文/C001.json');check(JSON.parse(new TextDecoder().decode(raw))[0].text==='Hello');
      const book=await lib.loadBook(id);check(book.b.id===book.m.id&&book.m.chapters[0]==='C001');
      const map=new Map();for(const f of book.m.files)map.set(f.path,await lib.readBytes(id,f.path));await lib.saveBook({id:'pofficial-book',summary:{title:'source'},files:map});
      lib.close();return {id,source:source.id};
    }''',{'good':archive(),'bad':archive(True)})
    page.reload();page.evaluate('''async ({id,source})=>{
      const {openBrowserLibrary}=await import('/browser-library.js');const lib=await openBrowserLibrary();if((await lib.books()).length!==2)throw Error('persistence');
      await lib.removeBook(id);await lib.removeSubscription(source);if((await lib.books()).length!==1||(await lib.subscriptions()).length!==0)throw Error('remove');
      let failed=false;try{await lib.readBytes(id,'数据/原文/C001.json')}catch{failed=true}if(!failed)throw Error('orphan file');
      if(!(await lib.readBytes('pofficial-book','数据/原文/C001.json')).length)throw Error('other source removed');lib.close();
    }''',result)
    private=browser.new_context().new_page();private.goto(url+'/browser-library.js');assert private.evaluate("async()=>{const {openBrowserLibrary}=await import('/browser-library.js');const lib=await openBrowserLibrary();return (await lib.books()).length===0}")
    assert all(method=='GET' and address.startswith(url) for method,address in requests),requests
    browser.close()
server.shutdown();print('PASS ZIP integrity, local persistence, canonical identity, subscriptions, removal, profile isolation, no upload')
