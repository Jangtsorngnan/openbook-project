// Node 18+. Read the short-lived grant on stdin, never from the command line.
import { readFileSync } from 'node:fs';
async function run() {
  const [origin, op, intentFile] = process.argv.slice(2);
  if (!origin || !['claim','propose'].includes(op) || (op==='propose'&&!intentFile))
    throw Error('node tools/openbook-harness.mjs <站点地址> claim | propose <计划.json>');
  const site=new URL(origin);
  if (site.origin!==origin.replace(/\/$/,'') ||
      !(site.protocol==='https:' || (site.protocol==='http:'&&['localhost','127.0.0.1','[::1]'].includes(site.hostname))))
    throw Error('请指定可信的 HTTPS 站点或本机地址');
  const grant=JSON.parse(readFileSync(0,'utf8').replace(/^\uFEFF/,''));
  const url=site.origin+'/api/review/manager_'+op;
  if (grant[op]!==url || !grant.token || !grant.task || !(grant.expires>Date.now()/1000))
    throw Error('站点与凭证不匹配或授权已过期');
  const body={task:grant.task};
  if(op==='propose'){
    body.intent=JSON.parse(readFileSync(intentFile,'utf8').replace(/^\uFEFF/,''));
    if (!grant.allowed_actions.includes(body.intent.action)) throw Error('操作未获授权');
  }
  const res=await fetch(url,{method:'POST',redirect:'error',signal:AbortSignal.timeout(15000),
    headers:{'Content-Type':'application/json','X-OBL':'1',Authorization:'Bearer '+grant.token},
    body:JSON.stringify(body)});
  if (!res.ok)throw Error('请求失败 '+res.status+'，请核对任务状态和权限');
  console.log(JSON.stringify(await res.json(),null,2));
}
run().catch(e=>{console.error(e instanceof SyntaxError?'凭证或计划格式错误':e.message);process.exitCode=1});
