import {openReview} from './review.js?v=7';

const status=document.querySelector('#adminStatus');
const grid=document.querySelector('.admin-grid');
const logout=document.querySelector('#logout');
async function serverApi(path,options){
  const response=await fetch('/api/'+path,{cache:'no-store',...options});
  if(!response.ok)throw Error('请求失败，请重新登录或刷新。');
  return response.json();
}
logout.onclick=async()=>{
  try{
    const result=await fetch('/api/logout',{method:'POST',headers:{'X-OBL':'1'}});
    if(!result.ok)throw Error();
    location.replace('/');
  }catch{status.hidden=false;status.textContent='退出失败，请重试。'}
};
window.addEventListener('pageshow',event=>{if(event.persisted)location.reload()});
window.addEventListener('pagehide',()=>{grid.hidden=true});
async function start(){
  const state=await serverApi('books');
  if(!state.admin){location.replace('/#login');return}
  logout.hidden=false;
  if(!state.review_available){status.textContent='本站未开启投稿审核。';return}
  const params=new URLSearchParams(location.search);
  const links=[...grid.querySelectorAll('[data-view]')];
  const active=links.find(a=>a.dataset.view===params.get('view'))||links[0];
  active.setAttribute('aria-current','page');
  document.title=active.textContent+' · 开放书库管理后台';
  status.hidden=true;grid.hidden=false;
  openReview({page:document.querySelector('main'),view:active.dataset.view,
    current:Object.fromEntries(['book','edition','chapter'].map(k=>[k,params.get(k)])),
    books:state.books.filter(b=>b.public&&!b.local),ai:state.ai_available,serverApi});
}
start().catch(e=>{status.hidden=false;status.textContent=e.message});
