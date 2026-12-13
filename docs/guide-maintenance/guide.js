const one=s=>document.querySelector(s),all=s=>Array.from(document.querySelectorAll(s))
const input=one('input'),results=one('section'),popup=one('dialog')
const index=[]
for(const a of all('article')){
 let item
 for(const e of a.children){
  if(e.matches('h1,h2,h3')){
   item={id:e.id||a.id,title:e.innerText,body:'',book:a.querySelector('h1').textContent}
   index.push(item)
  }else if(!e.matches('nav,footer'))item.body+=' '+e.textContent.trim()
 }
}
function show(){
 let target=document.getElementById(location.hash.slice(1))||one('article')
 let page=target.closest('article')||one('article')
 input.value=''
 results.hidden=true
 document.body.classList.remove('open')
 for(const a of all('article'))a.classList.toggle('active',a===page)
 for(const a of all('aside a'))a.classList.toggle('current',a.hash==='#'+page.id)
 one('.current').scrollIntoView({block:'nearest'})
 if(page===target)window.scrollTo(0,0)
 else target.scrollIntoView()
}
function search(){
 let tokens=input.value.trim().toLowerCase().split(/\s+/)
 if(!tokens[0])return show()
 results.hidden=false
 results.replaceChildren()
 all('article').forEach(a=>a.classList.remove('active'))
 document.body.classList.remove('open')
 let hits=index.filter(x=>tokens.every(t=>(x.title+x.body).toLowerCase().includes(t)))
 hits.sort((a,b)=>Number(b.title.toLowerCase().includes(tokens[0]))-Number(a.title.toLowerCase().includes(tokens[0])))
 let h=document.createElement('h2')
 h.textContent=hits.length?hits.length+' 个相关段落':'未找到结果，试试更短的词或错误码'
 results.append(h)
 for(const x of hits){
   let a=document.createElement('a'),span=document.createElement('span')
   a.href='#'+x.id
   a.textContent=x.book===x.title?x.title:x.book+' / '+x.title
   const start=Math.max(0,x.body.toLowerCase().indexOf(tokens[0])-24)
   span.textContent=x.body.slice(start,start+120)
   a.append(span)
   results.append(a)
 }
 window.scrollTo(0,0)
}
input.oninput=search
window.onhashchange=show
document.addEventListener('click',e=>{
 const a=e.target.closest('a')
 if(a&&a.hash&&a.hash===location.hash){e.preventDefault();show()}
})
one('#menu').onclick=()=>document.body.classList.toggle('open')
one('#theme').onclick=()=>document.body.classList.toggle('dark')
for(const img of all('figure img')){
 img.onclick=()=>{one('dialog img').src=img.src;popup.showModal()}
 img.onkeydown=e=>{if(e.key==='Enter')img.click()}
}
popup.onclick=()=>popup.close()
for(const pre of all('pre')){
 const btn=document.createElement('button')
 btn.textContent='复制'
 btn.onclick=async()=>{
   const code=pre.querySelector('code')
   try{await navigator.clipboard.writeText(code.textContent);btn.textContent='已复制'}
   catch{
     const r=document.createRange()
     r.selectNodeContents(code)
     getSelection().removeAllRanges()
     getSelection().addRange(r)
     btn.textContent=document.execCommand('copy')?'已复制':'请按 Ctrl+C'
   }
 }
 pre.prepend(btn)
}
show()
if(window.parent!==window){
 // 内嵌模式只接收宿主的章节跳转，不允许外部网页替换手册。
 window.addEventListener('message',e=>{
   if(e.source!==parent||typeof e.data?.topic!=='string')return
   const id=e.data.topic
   if(!document.getElementById(id)?.matches('article,h2,h3'))return
   if(location.hash==='#'+id)show()
   else location.replace('#'+id)
 })
 window.addEventListener('keydown',e=>{
   if(e.key==='F1')e.preventDefault()
   if(e.key==='Escape'&&!one('dialog[open]')&&!input.value){
     e.preventDefault()
     parent.postMessage('nm-help-close','*')
   }
 })
 const external=document.createElement('dialog')
 external.innerHTML='<h3>在浏览器中打开外部资料</h3><p>复制网址，粘贴到系统浏览器中访问。</p><input readonly aria-label="外部网址"><p><button>复制网址</button> <button>关闭</button></p>'
 external.style.padding='20px'
 external.style.width='min(520px,90vw)'
 const field=external.querySelector('input')
 field.style.width='100%'
 const copy=external.querySelector('button')
 copy.onclick=()=>{
   field.select()
   copy.textContent=document.execCommand('copy')?'已复制':'请按 Ctrl+C'
 }
 external.querySelector('button:last-child').onclick=()=>external.close()
 document.body.append(external)
 document.addEventListener('click',e=>{
   const a=e.target.closest('a[href^="https://"]')
   if(!a)return
   e.preventDefault()
   field.value=a.href
   copy.textContent='复制网址'
   external.showModal()
   field.select()
 })
}
