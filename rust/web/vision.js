const sample=document.querySelector('section');
const compare=document.querySelector('#compare'), swap=document.querySelector('#swap');
compare.onclick=()=>{
  const on=sample.classList.toggle('compare');
  compare.setAttribute('aria-expanded',String(on));
  compare.textContent=on?'收起原文':'看原文';
};
swap.onclick=()=>{
  const on=sample.classList.toggle('alternate');
  swap.setAttribute('aria-pressed',String(on));
  swap.textContent=on?'换回原译':'换个译法';
};
