// Node 24, Windows Edge. Run inside guide-maintenance or from project root.
const fs=require('node:fs'), path=require('node:path'), {pathToFileURL}=require('node:url')
const {marked}=require('marked'),{chromium}=require('playwright-core')
const here=__dirname,root=path.resolve(here,'../user-guide')
const get=file=>fs.readFileSync(path.join(root,file),'utf8').trim()
const save=(file,body)=>fs.writeFileSync(path.join(root,file),body+'\n')
const files=fs.readdirSync(root).filter(x=>/^\d.*\.md$/.test(x)).sort()
const titles=files.map(f=>get(f).split('\n')[0].slice(2).trim())
const link=(f,label)=>'['+label+']('+f+')'
const toc=files.map((f,i)=>'- '+link(f,f.split('-')[0]+'　'+titles[i]))
save('README.md',`# wheat-translator 使用手册

Windows x64　·　v1.0.0　·　2026 年 12 月 15 日

## 今天要做什么

第一次使用请依次看 [安装](02-install.md) → [模型](04-models.md) → [配置翻译](05-service.md) → [两页练习](03-quick.md)。只想校对已有译稿，直接到[工作台](09-desk.md)。需要交付，先[备份](14-data.md)再[导出](11-export.md)。

[改善人名和语气](08-quality.md) · [修复残字与排版](09-fixes.md) · [查默认参数](12-settings.md) · [换机](14-data.md) · [快捷键](17-reference.md)

## 按现象查找

[软件打不开](15a-start.md) · [没找到模型或显存不足](15b-model.md) · [API 报错](15c-api.md) · [原图打不开](15d-import.md) · [进度卡住](15e-task.md) · [漏翻错翻](15f-text.md) · [文字溢出](15g-layout.md) · [缺底图或恢复失败](15h-data.md)

软件左下「使用帮助」打开首页，F1 查看当前功能，Esc 返回。外部资料可复制网址到浏览器访问。离线帮助可搜错误码、功能名或短语。PDF 用书签或 Ctrl+F。截图来自隔离便携版，使用自制样页、手填译文和本机自动翻译结果，灰条遮住本机路径。示例中的模型与供应商不代表实时可用性。云端请求、第三方插件与换机恢复仅按实现和资料说明。

## 完整目录

${toc.join('\n')}`)
files.forEach((f,i)=>{
 const content=get(f).split('<!-- nav -->')[0].trim()
 const nav=[link('README.md','目录'),i?link(files[i-1],'上一节'):'',i+1<files.length?link(files[i+1],'下一节'):''].filter(Boolean)
 save(f,content+'\n\n<!-- nav -->\n\n'+nav.join(' · '))
})
files.unshift('README.md')
titles.unshift('手册首页')
const ids=files.map(f=>f==='09-fixes.md'?'p09fixes':'p'+f.split(/[.-]/)[0])
const num=f=>files.indexOf(f)
const assets=get('04-models.md').matchAll(/\x60{3}json\s+([\s\S]*?)\x60{3}/g)
for(const [,json] of assets)save('assets/'+JSON.parse(json).task+'.json',json.trim())
const marks={
 import:[62,9,19,24],desk:[72.5,6,4.5,6],ready:[18,27,78,23],provider:[74,24,21,6],
 inspector:[74,27,24,19],export:[35,61,30,6],fullbackup:[18,23,44,9],models:[18,22,15,5],
 local:[75,36,21,14],reader:[17,6,64,7],style:[18,24,74,12],shelf:[18,68,17,6],backup:[18,35,50,8]
}
const markRules=Object.entries(marks).map(([name,box])=>
  'figure.'+name+' i{'+box.map((x,j)=>['left','top','width','height'][j]+':'+x+'%').join(';')+'}'
).join('\n')
const embed=v=>fs.readFileSync(path.join(root,v)).toString('base64')
const pages=files.map((f,i)=>{
 let n=0,subs=[]
 let body=marked.parse(get(f).split('<!-- nav -->')[0])
 .replace(/href="([^"]+\.md)"/g,(_,x)=>{
   if(num(x)<0)throw Error(x)
   return 'href="#'+ids[num(x)]+'"'
 })
 .replaceAll('href="assets/practice.png"','class="dl" download="practice.png" href="data:image/png;base64,'+embed('assets/practice.png')+'"')
 .replace(/href="(assets\/(\w+)\.json)"/g,(_,v,t)=>'class="dl" download="'+t+'.json" href="data:application/json;base64,'+embed(v)+'"')
 .replace(/<h([23])>(.*?)<\/h\1>/g,(_,l,t)=>{
    const id=ids[i]+'-'+(++n)
    if(l==='2')subs.push('<a href="#'+id+'">'+t+'</a>')
    return '<h'+l+' id="'+id+'">'+t+'</h'+l+'>'
 })
 .replace(/<p><img src="(assets\/(\w+)\.png)" alt="([^"]*)".*?><\/p>/g,(_,v,name,caption)=>{
   const box=marks[name],pos=box?'<i data-num="'+caption.slice(0,2)+'">'+caption.slice(0,2)+'</i>':''
   return '<figure class="'+name+'"><div><img tabindex="0" src="data:image/png;base64,'+embed(v)+'" alt="'+caption+'">'+pos+'</div><figcaption>图 '+caption+'</figcaption></figure>'
 })
 .replaceAll('<table>','<div class="grid"><table>').replaceAll('</table>','</table></div>')
 if(i)body=body.replace('</h1>','</h1><nav>'+subs.join('')+'</nav>')
 const foot=[i-1,0,i+1].filter((x,j)=>x>=0&&x<files.length&&(j!==0||x!==0))
 return '<article id="'+ids[i]+'">'+body+'<footer>'+foot.map(x=>'<a href="#'+ids[x]+'">'+titles[x]+'</a>').join('')+'</footer></article>'
})
const local=f=>fs.readFileSync(path.join(here,f),'utf8')
const nav=ids.map((id,i)=>'<a href="#'+id+'"><small>'+(i?files[i].split('-')[0]:'⌂')+'</small>'+titles[i]+'</a>').join('')
const html=`<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>wheat-translator · 使用手册</title>
<style>${local('guide.css')}${markRules}</style><body>
<header><button id="menu">目录</button><b>WHEAT-TRANSLATOR　/　v1.0</b><input type="search" aria-label="全文搜索" placeholder="搜功能、报错或错误码"><button id="theme">深浅色</button></header>
<aside>${nav}</aside><main><section></section>${pages.join('')}</main><dialog><button>关闭 ×</button><img alt="放大预览"></dialog>
<script>${local('guide.js')}</script></body></html>`
save('index.html',html)
;(async()=>{
 const b=await chromium.launch({channel:'msedge'})
 try{
 const p=await b.newPage()
 await p.goto(pathToFileURL(path.join(root,'index.html')).href)
 await p.emulateMedia({media:'print'})
 await p.evaluate(()=>{document.querySelectorAll('.dl').forEach(a=>a.removeAttribute('href'))})
 await p.pdf({path:path.join(root,'wheat-translator.pdf'),format:'A4',outline:true,tagged:true,printBackground:true,
 margin:{top:'17mm',bottom:'18mm',left:'17mm',right:'17mm'},displayHeaderFooter:true,
 headerTemplate:'<span></span>',footerTemplate:'<div style="width:100%;margin:0 17mm;font:9px Arial;color:#43646b">wheat-translator　/　v1.0.0 <span style="float:right"><span class="pageNumber"></span> / <span class="totalPages"></span></span></div>'})
 }finally{await b.close()}
})()
