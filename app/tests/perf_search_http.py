"""Opt-in HTTP release benchmark, private synthetic data only; no external calls by default.

Run cargo build --release --locked; then from repository root:
  python app/tests/perf_search_http.py --rust-bin app/target/release/openbook-server
  python app/tests/perf_search_http.py --rust-bin ... --books 10,100,500 --samples 31 --concurrency 1,5
  # Optional: real configured official HTTPS origin and proxy, not a fixture substitute:
  python app/tests/perf_search_http.py --rust-bin ... --books 10 --proxy-samples 5

Outputs JSON Lines. Cold means new process/first query (OS disk cache not flushed).
RSS and HWM are the server process Linux /proc values, null on other OSes.
No absolute timing assertions: hardware, filesystem and network affect these numbers.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.client
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]


def put(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False), encoding='utf-8')


def fixture(root, count, chapters, blocks):
    books = root / 'books'
    for i in range(count):
        book = books / f'fixture-{i:06}' / '数据'
        put(book / '项目.json', {'reader_id': 'b' + hashlib.sha256(str(i).encode()).hexdigest()[:12],
            'title': f'哲学研究 volume {i:06}', 'author': f'作者{i%10:02}', 'edition': 'V1',
            'source_language': 'en', 'target_language': 'zh','public_tags': ['哲学' if i%10==7 else '文学']})
        for j in range(chapters):
            name=f'C{j+1:03}.json'; rows=[]; tr={}
            for k in range(blocks):
                bid=f'C{j+1:03}-B{k+1:04}'
                txt=(f'This synthetic paragraph discusses ethics, culture and language; passage {j:03}/{k:03}. '*3)
                if i==count-1 and j==chapters-1 and k==blocks-1: txt += ' uniquephraseonlylast'
                rows.append({'id':bid,'kind':'paragraph','text':txt}); tr[bid]='这是合成的中英段落，讨论伦理、文化和语言。'*4
            put(book/'原文'/name, rows); put(book/'V1'/name,tr)
    return books


def req(port,path,timeout=120):
    start=time.perf_counter(); conn=http.client.HTTPConnection('127.0.0.1',port,timeout=timeout)
    try:
        conn.request('GET',path); res=conn.getresponse(); data=res.read()
        return res.status,data,(time.perf_counter()-start)*1000
    finally: conn.close()


def checked_request(port,path,expected):
    status,body,elapsed=req(port,path)
    assert status==200,(status,body[:300]); result=json.loads(body)
    assert result['total_books']==expected,(path,expected,result['total_books'])
    return elapsed,len(body)


def measure_batch(port,path,expected,samples,concurrency):
    # Closed-loop independent requests. One HTTP connection per request, same query
    # for comparability; wall-clock throughput includes client scheduling/validation.
    with ThreadPoolExecutor(max_workers=concurrency) as pool:
        start=time.perf_counter()
        results=list(pool.map(lambda _:checked_request(port,path,expected),range(samples)))
        wall=time.perf_counter()-start
    times,sizes=zip(*results)
    return {'concurrency':concurrency,'warm':stats(times),'batch_wall_ms':wall*1000,
            'requests_per_second':samples/wall,'response_bytes':max(sizes)}


def proc_mem(pid):
    try:
        info=Path(f'/proc/{pid}/status').read_text(); result={}
        for name in ('VmRSS','VmHWM'):
            result[name+'_kib']=int(next(line for line in info.splitlines() if line.startswith(name+':')).split()[1])
        return result
    except (OSError,StopIteration,ValueError): return {'VmRSS_kib':None,'VmHWM_kib':None}


def stats(values):
    a=sorted(values); pick=lambda x:a[max(0,math.ceil(len(a)*x)-1)]
    return {'samples':len(a),'p50_ms':pick(.5),'p95_ms':pick(.95),'max_ms':max(a)}


def emit(**row): print(json.dumps(row,ensure_ascii=False),flush=True)


def run(args,count):
    with tempfile.TemporaryDirectory(prefix='openbook-perf-') as tmp:
        root=Path(tmp); tick=time.perf_counter(); books=fixture(root,count,args.chapters,args.blocks)
        size=sum(p.stat().st_size for p in books.rglob('*.json'))
        emit(layer='fixture',books=count,chapters_per_book=args.chapters,blocks_per_chapter=args.blocks,bytes=size,setup_ms=(time.perf_counter()-tick)*1000)
        with socket.socket() as s:s.bind(('127.0.0.1',0)); port=s.getsockname()[1]
        env={k:v for k,v in os.environ.items() if not k.startswith('OBL_')}
        env.update(OBL_DATA=str(root/'data'),OBL_BOOKS_DIR=str(books),OBL_WEB_DIR=str(ROOT/'app/web'))
        with (root/'server.log').open('w+') as log:
            tick=time.perf_counter(); proc=subprocess.Popen([str(args.rust_bin.resolve()),'serve','--host','127.0.0.1','--port',str(port)],cwd=ROOT/'app',env=env,stdout=log,stderr=subprocess.STDOUT)
            try:
                deadline=tick+120
                while True:
                    if proc.poll() is not None or time.perf_counter()>deadline:
                        log.seek(0); raise RuntimeError('server startup failed: '+log.read()[-2000:])
                    try:
                        if req(port,'/',timeout=2)[0]==200:break
                    except OSError:pass
                    time.sleep(.02)
                emit(layer='http-startup',books=count,cold_process_ms=(time.perf_counter()-tick)*1000,**proc_mem(proc.pid))
                cases=[('title',f'volume {count-1:06}',1),('author','作者07',(count-1-7)//10+1 if count>7 else 0),('tag','哲学',(count-1-7)//10+1 if count>7 else 0),('content','uniquephraseonlylast',1),('content','nevermatchedtokenzero',0)]
                for field,q,expected in cases:
                    path='/api/search?'+urlencode({'mode':'exact','field':field,'q':q,'limit':30})
                    first,_=checked_request(port,path,expected)
                    for concurrency in args.concurrency:
                        before=proc_mem(proc.pid)
                        metrics=measure_batch(port,path,expected,args.samples,concurrency)
                        emit(layer='http-search',books=count,field=field,query=q,expected_matches=expected,first_ms=first,rss_before=before,rss_after=proc_mem(proc.pid),**metrics)
                if args.proxy_samples:
                    st,body,_=req(port,'/api/public-sources'); assert st==200
                    source=next(s for s in json.loads(body) if s['kind']=='official')
                    proxy=[]; direct=[]; failures=[]
                    for _ in range(args.proxy_samples):
                        try:
                            status,data,ms=req(port,source['transport_url'],timeout=40)
                            if status!=200:raise RuntimeError(f'proxy HTTP {status}')
                            started=time.perf_counter()
                            with urlopen(source['url'],timeout=40) as res: raw=res.read(4*1024*1024+1)
                            direct_ms=(time.perf_counter()-started)*1000
                            if hashlib.sha256(raw).digest()!=hashlib.sha256(data).digest(): raise RuntimeError('origin changed or proxy mismatch')
                            proxy.append(ms);direct.append(direct_ms)
                        except (OSError,RuntimeError,ValueError) as exc:failures.append(str(exc))
                    emit(layer='live-official-proxy',matched_pairs=len(proxy),attempts=args.proxy_samples,proxy=stats(proxy) if proxy else None,direct=stats(direct) if direct else None,failures=failures,rss=proc_mem(proc.pid))
            finally:
                proc.terminate()
                try:proc.wait(timeout=10)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--rust-bin',required=True,type=Path);p.add_argument('--books',default='10,100,500');p.add_argument('--chapters',type=int,default=8);p.add_argument('--blocks',type=int,default=24);p.add_argument('--samples',type=int,default=31);p.add_argument('--concurrency',default='1',help='Comma-separated worker counts, e.g. 1,5');p.add_argument('--proxy-samples',type=int,default=0);args=p.parse_args()
    counts=[int(x) for x in args.books.split(',')]; assert counts and 1<=min(counts)<=max(counts)<=1000 and 1<=args.chapters<=30 and 1<=args.blocks<=100 and 1<=args.samples<=100 and 0<=args.proxy_samples<=10
    try:args.concurrency=list(dict.fromkeys(int(x) for x in args.concurrency.split(',')))
    except ValueError:p.error('concurrency must be comma-separated integers')
    if not args.concurrency or any(not 1<=n<=min(10,args.samples) for n in args.concurrency):p.error('concurrency must be 1–10 and no greater than samples')
    if not args.rust_bin.is_file():p.error('release Rust server binary missing; build first')
    for n in counts:run(args,n)
