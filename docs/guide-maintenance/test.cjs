const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict')
const {pathToFileURL}=require('node:url')
const {chromium}=require('playwright-core')
const root=path.resolve(__dirname,'../user-guide')
const files=fs.readdirSync(root).filter(x=>x.endsWith('.md'))
const read=f=>fs.readFileSync(path.join(root,f),'utf8')
const content=files.map(read).join('\n')
for(const [,link] of content.matchAll(/\]\(([^)]+)\)/g)){
 if(!/^https?:/.test(link))assert(fs.existsSync(path.join(root,link)),link)
}
for(const [,s] of content.matchAll(/\x60{3}json\s+([\s\S]*?)\x60{3}/g)){
 const m=JSON.parse(s)
 if(m.task)assert.deepEqual(JSON.parse(read('assets/'+m.task+'.json')),m)
}
assert(!/C:\\Users\\\d+|sk-[a-zA-Z0-9]{16}/i.test(content))
;(async()=>{
 const b=await chromium.launch({channel:'msedge'})
 try{
 const p=await b.newPage({offline:true})
 const errors=[]
 p.on('pageerror',e=>errors.push(e.message))
 p.on('request',r=>{if(/^http/.test(r.url()))errors.push(r.url())})
 const url=pathToFileURL(path.join(root,'index.html')).href
 await p.goto(url)
 p.setDefaultTimeout(2500)
 const q=s=>p.locator(s).first()
 const info=await p.evaluate(()=>{
  const ids=Array.from(document.querySelectorAll('[id]'),e=>e.id)
  return [ids.length===new Set(ids).size,Array.from(document.links).every(a=>!a.hash||ids.includes(a.hash.slice(1))),
   Array.from(document.images).every(a=>!a.getAttribute('src')||a.naturalWidth>0),
   document.querySelectorAll('article').length,document.querySelectorAll('figure').length]
 })
 assert.deepEqual(info.slice(0,4),[true,true,true,files.length])
 for(const a of await p.locator('aside a').all()){
   await a.click()
   await p.waitForFunction(h=>document.querySelector('article.active').id===h, (await a.getAttribute('href')).slice(1))
 }
 for(const [term,id] of [['404','p15c'],['SHA-256 不匹配','p15b'],['漏检测','p15f'],['database is locked','p15h'],['S48','p12']]){
   await q('input').fill(term)
   await q('section a[href^="#'+id+'"]').click()
   await p.waitForSelector('#'+id+'.active')
 }
 await p.goto(url+'#p03')
 const download=p.waitForEvent('download')
 await q('#p03 a.dl').click()
 assert.deepEqual(fs.readFileSync(await (await download).path()),fs.readFileSync(path.join(root,'assets/practice.png')))
 await p.goto(url+'#p04')
 await q('#p04 pre button').click()
 await p.waitForFunction(()=>document.querySelector('#p04 pre button').textContent!=='复制')
 console.log('copy',await q('#p04 pre button').textContent())
 await q('#p04 img').click()
 assert(await q('dialog').isVisible())
 await p.keyboard.press('Escape')
 await q('#theme').click()
 assert(await q('.dark').count())
 await p.setViewportSize({width:390,height:812})
 await q('#menu').click()
 await q('aside a[href="#p03"]').click()
 await p.waitForSelector('#p03.active')
 for(const id of await p.locator('article').evaluateAll(a=>a.map(e=>e.id))){
   await p.goto(url+'#'+id)
   await p.waitForSelector('#'+id+'.active')
   assert(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),id)
 }
 assert.deepEqual(errors,[])
 console.log('offline OK',info,'issues',content.match(/^## [A-H]\d\d /gm).length,'settings',content.match(/^\|S\d\d /gm).length)
 }finally{await b.close()}
})()
