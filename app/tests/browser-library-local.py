"""Real Chromium IndexedDB private-library regression (no external network)."""
import base64, hashlib, io, json, os, zipfile
from pathlib import Path
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from threading import Thread
from playwright.sync_api import sync_playwright

web=Path(__file__).resolve().parents[1]/'web'
root='测试书/'
files={'数据/项目.json':json.dumps({'title':'私人示例','author':'作者','edition':'V1','source_language':'en','target_language':'zh'}).encode(),'数据/原文/C001.json':b'[{"id":"p1","kind":"paragraph","text":"Hello"}]','数据/译文/zh/V1/C001.json':b'{"p1":"hello"}'}
manifest={'schema':1,'id':'book','bytes':sum(map(len,files.values())),'edition':'V1','chapters':['C001'],'files':[{'path':p,'bytes':len(b),'sha256':hashlib.sha256(b).hexdigest()} for p,b in files.items()]}

def archive(bad=False):
    buffer=io.BytesIO()
    with zipfile.ZipFile(buffer,'w',zipfile.ZIP_DEFLATED) as z:
        for p,b in files.items():z.writestr(root+p,b+b' ' if bad and 'V1' in p else b)
        z.writestr(root+'manifest.json',json.dumps(manifest,ensure_ascii=False))
    return base64.b64encode(buffer.getvalue()).decode()

def order_archive(chapters):
    ordered_files={
        '数据/原文/C010.json':b'[{"id":"p10","kind":"paragraph","text":"second"}]',
        '数据/原文/C020.json':b'[{"id":"p20","kind":"paragraph","text":"first"}]',
    }
    ordered_manifest={'schema':1,'id':'ordered-book','bytes':sum(map(len,ordered_files.values())),
        'edition':'V1','chapters':chapters,'files':[{'path':p,'bytes':len(b),'sha256':hashlib.sha256(b).hexdigest()} for p,b in ordered_files.items()]}
    buffer=io.BytesIO()
    with zipfile.ZipFile(buffer,'w',zipfile.ZIP_DEFLATED) as z:
        for p,b in ordered_files.items():z.writestr(root+p,b)
        z.writestr(root+'manifest.json',json.dumps(ordered_manifest,ensure_ascii=False))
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
      const id='legacy-copy',enc=new TextEncoder();
      const oldFiles=new Map([['数据/原文/C001.json',enc.encode('[{"id":"p","kind":"paragraph","text":"Hello"}]')]]);
      await lib.saveBook({id,summary:{title:'私人示例'},files:oldFiles});
      check((await lib.books()).length===1);check((await lib.book(id)).summary.title==='私人示例');
      let failed=false;try{await lib.importFiles([zip(good)])}catch{failed=true}check(failed);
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
    # Real Chromium file handles, origin-private filesystem as disposable stand-in
    # for a user-selected folder. Permission state is explicitly simulated; no
    # OS file picker or user filesystem is accessed by this fixture.
    page.evaluate('''async ({good,bad})=>{
      const {openBrowserLibrary}=await import('/browser-library.js');
      const req=indexedDB.open('openbook-v1-upgrade-test',1);
      await new Promise((resolve,reject)=>{
        req.onupgradeneeded=()=>{const db=req.result;db.createObjectStore('books',{keyPath:'id'});db.createObjectStore('files');const store=db.createObjectStore('subscriptions',{keyPath:'id'});store.put({id:'old',name:'old',url:'https://old.example/catalog.json'});};
        req.onsuccess=resolve;req.onerror=reject;
      });req.result.close();
      const lib=await openBrowserLibrary({database:'openbook-v1-upgrade-test'}),assert=(v,msg)=>{if(!v)throw Error(msg)};
      assert((await lib.subscriptions()).length===1,'v1 state migrated');
      assert(!(await lib.directoryStatus()).configured,'startup cannot select or scan');
      let access='granted';
      const proto=FileSystemHandle.prototype,oldQuery=proto.queryPermission,oldRequest=proto.requestPermission;
      Object.defineProperty(proto,'queryPermission',{configurable:true,value:async()=>access});
      Object.defineProperty(proto,'requestPermission',{configurable:true,value:async()=>access});
      try{
        const root=await navigator.storage.getDirectory(),folder=await root.getDirectoryHandle('selected-library',{create:true});
        const user=await folder.getDirectoryHandle('existing-book',{create:true});
        const data=await user.getDirectoryHandle('数据',{create:true}),original=await data.getDirectoryHandle('原文',{create:true});
        async function write(dir,name,text){const w=await (await dir.getFileHandle(name,{create:true})).createWritable();await w.write(text);await w.close();}
        const originalText='[{"id":"p1","kind":"paragraph","text":"existing personal text"}]';
        await write(data,'项目.json','{"title":"已有书"}');await write(original,'C001.json',originalText);
        await lib.setDirectory(folder);assert((await lib.directoryStatus()).name==='selected-library','selected handle');
        assert((await lib.books()).length===1,'selection discovers the book');
        const sync=await lib.syncDirectory();assert(sync.ids.length===1&&sync.skipped.length===0,'authorized raw folder indexed');
        const localId=sync.ids[0],local=await lib.loadBook(localId),map=new Map();
        assert(local.summary.storage==='folder'&&typeof local.readFile==='function','folder is the source of the book');
        for(const p of ['数据/项目.json','数据/原文/C001.json'])map.set(p,await lib.readBytes(localId,p));
        const changedText='[{"id":"p1","kind":"paragraph","text":"changed on disk"}]';
        await write(original,'C001.json',changedText);
        assert(new TextDecoder().decode(await lib.readBytes(localId,'数据/原文/C001.json'))===changedText,'read hits the filesystem');
        globalThis.BookLanguages={code:v=>v||''};
        const {openPublicShelf}=await import('/public-source-reader.js');
        const reader=await openPublicShelf(lib,{onlyLocal:true});
        const rows=await reader.request('book/'+localId+'/chapter/C001');
        assert(rows[0].text==='changed on disk','reader route consumes linked files');
        await write(original,'C001.json',originalText);
        const zip=s=>new File([Uint8Array.from(atob(s),c=>c.charCodeAt(0))],'book.zip');
        const count=async store=>{
          const req=indexedDB.open('openbook-v1-upgrade-test');
          const db=await new Promise((resolve,reject)=>{req.onsuccess=()=>resolve(req.result);req.onerror=reject;});
          const n=db.transaction(store).objectStore(store).count();
          return new Promise((resolve,reject)=>{n.onsuccess=()=>{db.close();resolve(n.result)};n.onerror=reject;});
        };
        assert(await count('files')===0&&await count('books')===0,'index has no IndexedDB book copies');
        const id='r'+'a'.repeat(64),saved=await lib.saveBook({id,summary:{title:'selected source book'},files:map});
        assert(!saved.directoryWarning,'authorized filesystem write');
        const names=[];for await(const [name] of folder.entries())names.push(name);
        const generated=names.find(n=>n.startsWith('openbook-'));assert(generated&&names.length===2,'unique new book directory');
        const savedFolder=await folder.getDirectoryHandle(generated),manifest=JSON.parse(await (await (await savedFolder.getFileHandle('manifest.json')).getFile()).text());
        assert(manifest.id===id&&manifest.files.length===map.size,'standard manifest written');
        let invalid=false;try{await lib.importFiles([zip(bad)])}catch{invalid=true}
        assert(invalid&&(await lib.books()).length===2,'bad ZIP cannot enter the library');
        const [imported]=await lib.importFiles([zip(good)]),reimport=await lib.importFiles([zip(good)]);
        assert(reimport[0]===imported&&(await lib.books()).length===3,'manual import writes one disk copy');
        assert((await lib.book(imported)).summary.storage==='folder','manual import also opens from disk');
        assert(await count('files')===0&&await count('books')===0,'selected destinations never shadow write');
        // Native catalog cards use the same validated acquisition path for a selected folder.
        const {saveCatalogBookToFolder}=await import('/public-source-reader.js');
        const enc=new TextEncoder(),hash=async b=>[...new Uint8Array(await crypto.subtle.digest('SHA-256',b))].map(x=>x.toString(16).padStart(2,'0')).join('');
        const sourceUrl='https://books.example/catalog.json',sourceId=await hash(enc.encode(sourceUrl));
        const bookId='source-test',remoteId='r'+await hash(enc.encode(sourceId+':'+bookId));
        const remote=new Map();
        let byteCount=0;const manifestFiles=[];
        for(const [path,bytes] of map){manifestFiles.push({path,bytes:bytes.length,sha256:await hash(bytes)});byteCount+=bytes.length;remote.set('book/'+path,bytes);}
        const manifestPath='book/manifest.json';
        const remoteManifest=enc.encode(JSON.stringify({schema:1,id:bookId,edition:'V1',chapters:['C001'],bytes:byteCount,files:manifestFiles}));
        const revision=await hash(remoteManifest);
        remote.set(manifestPath,remoteManifest);
        remote.set('catalog.json',enc.encode(JSON.stringify({schema:1,books:[{id:bookId,title:'下载测试',path:'book',bytes:byteCount,locator:{kind:'repo-relative',manifest:manifestPath,sha256:revision}}]})));
        const fetchBefore=window.fetch;
        window.fetch=async url=>{
          const path=decodeURIComponent(new URL(url).pathname.slice(1));
          if(!remote.has(path))throw Error('unexpected catalog fixture path');
          return new Response(remote.get(path));
        };
        try{
          await saveCatalogBookToFolder(lib,{id:sourceId,url:sourceUrl,kind:'custom',name:'测试来源'},{id:remoteId,book_id:bookId,revision});
          const catalogCopy=(await lib.book(remoteId)).summary;
          assert(catalogCopy.storage==='folder'&&catalogCopy.source_revision===revision,'catalog acquisition uses chosen directory');
          assert(await count('files')===0&&await count('books')===0,'catalog acquisition does not shadow write');
        }finally{window.fetch=fetchBefore;}
        names.length=0;for await(const [name] of folder.entries())names.push(name);
        const existingText=await (await (await original.getFileHandle('C001.json')).getFile()).text();
        assert(existingText===originalText,'never overwrites user files');
        const again=await lib.syncDirectory();assert(again.ids.includes(id)&&(await lib.books()).length===4,'same already installed download retains identity');
        lib.close();
        const reopened=await openBrowserLibrary({database:'openbook-v1-upgrade-test'});
        assert((await reopened.directoryStatus()).configured,'saved directory handle persisted');
        // Capture destination at the start of an acquisition, hold it behind a
        // controlled network barrier, then change the folder during the wait.
        const alternate=await root.getDirectoryHandle('alternate-library',{create:true});
        let release;const barrier=new Promise(resolve=>release=resolve);
        const inFlight=(async()=>{const destination=reopened.captureDestination();await barrier;return reopened.saveBook({id:'r'+'c'.repeat(64),summary:{},files:map,destination});})();
        await reopened.setDirectory(alternate);release();let changed=false;
        try{await inFlight}catch{changed=true}
        assert(changed&&!(await reopened.book('r'+'c'.repeat(64))),'changed destination rejects instead of shadow writing');
        assert((await reopened.books()).length===0,'empty selected library is valid');
        const otherNames=[];for await(const [n] of alternate.entries())otherNames.push(n);
        assert(otherNames.length===0,'in-flight acquisition never writes to newly selected folder');
        await root.removeEntry('alternate-library');
        let missing=false;try{await reopened.syncDirectory()}catch(e){missing=e.message.includes('找不到已选书库')}
        assert(missing,'missing authorized folder reports an actionable error');
        const originalNames=[];for await(const [n] of folder.entries())originalNames.push(n);
        assert(JSON.stringify(originalNames.sort())===JSON.stringify(names.sort()),'changed destination did not write old folder either');
        await reopened.setDirectory(folder);
        let releaseUnlink;const unlinkBarrier=new Promise(resolve=>releaseUnlink=resolve);
        const unlinkInFlight=(async()=>{const destination=reopened.captureDestination();await unlinkBarrier;return reopened.saveBook({id:'r'+'d'.repeat(64),summary:{},files:map,destination});})();
        await reopened.forgetDirectory();releaseUnlink();let unlinked=false;
        try{await unlinkInFlight}catch{unlinked=true}
        assert(unlinked&&!(await reopened.book('r'+'d'.repeat(64))),'unlink during download cannot fall back silently');
        const unlinkNames=[];for await(const [n] of folder.entries())unlinkNames.push(n);
        assert(JSON.stringify(unlinkNames.sort())===JSON.stringify(names.sort()),'unlink during acquisition did not write old folder');
        await reopened.setDirectory(folder);
        access='denied';assert((await reopened.directoryStatus()).permission==='denied','revocation visible');
        let rejected=false;try{await reopened.syncDirectory()}catch{rejected=true}assert(rejected,'revoked access blocks scan');
        let writeDenied=false;try{await reopened.saveBook({id:'r'+'b'.repeat(64),summary:{},files:map})}catch{writeDenied=true}
        assert(writeDenied&&!(await reopened.book('r'+'b'.repeat(64))),'denied destination never creates a hidden browser copy');
        const after=[];for await(const [name] of folder.entries())after.push(name);
        assert(JSON.stringify(after.sort())===JSON.stringify(names.sort()),'no filesystem write after permission denial');
        await reopened.forgetDirectory();assert(!(await reopened.directoryStatus()).configured,'unlink stops filesystem access');
        const disk=await folder.getDirectoryHandle(generated);assert(await disk.getFileHandle('manifest.json'),'unlink keeps all user files');
        reopened.close();
      }finally{
        if(oldQuery)Object.defineProperty(proto,'queryPermission',{configurable:true,value:oldQuery});else delete proto.queryPermission;
        if(oldRequest)Object.defineProperty(proto,'requestPermission',{configurable:true,value:oldRequest});else delete proto.requestPermission;
      }
    }''',{'good':archive(),'bad':archive(True)})
    # A valid ZIP's non-filename chapter order survives disk-only import and
    # reopening the linked folder, without reading unrelated chapter files in the index.
    page.evaluate('''async ({good,bad})=>{
      const {openBrowserLibrary}=await import('/browser-library.js');
      const {openPublicShelf}=await import('/public-source-reader.js');
      const proto=FileSystemHandle.prototype,old=proto.queryPermission;
      Object.defineProperty(proto,'queryPermission',{configurable:true,value:async()=> 'granted'});
      try{
        const root=await navigator.storage.getDirectory();
        const folder=await root.getDirectoryHandle('order-regression',{create:true});
        let lib=await openBrowserLibrary({database:'openbook-order-regression'});
        const zip=s=>new File([Uint8Array.from(atob(s),c=>c.charCodeAt(0))],'order.zip');
        await lib.setDirectory(folder);
        let rejected=false;try{await lib.importFiles([zip(bad)])}catch(e){rejected=e.message.includes('章节清单')}
        if(!rejected||(await lib.books()).length!==0)throw Error('duplicate chapter manifest admitted');
        const [id]=await lib.importFiles([zip(good)]);
        lib.close();
        lib=await openBrowserLibrary({database:'openbook-order-regression'});
        const book=await lib.loadBook(id);
        if(book.m.chapters.join(',')!=='C020,C010'||book.summary.start!=='C020')throw Error('linked directory lost manifest order');
        const reader=await openPublicShelf(lib,{onlyLocal:true}),meta=await reader.request('book/'+id);
        if(meta.toc.map(c=>c.id).join(',')!=='C020,C010'||meta.start!=='C020')throw Error('reader order changed');
        if((await reader.request('book/'+id+'/chapter/C020'))[0].text!=='first')throw Error('chapter identity changed');
        lib.close();
      }finally{
        if(old)Object.defineProperty(proto,'queryPermission',{configurable:true,value:old});else delete proto.queryPermission;
      }
    }''',{'good':order_archive(['C020','C010']),'bad':order_archive(['C020','C020'])})
    assert all(method=='GET' and address.startswith(url) for method,address in requests),requests
    browser.close()
server.shutdown();print('PASS ZIP integrity, cached copies, subscriptions, linked filesystem reads, disk-only import, no overwrite and revocation')
