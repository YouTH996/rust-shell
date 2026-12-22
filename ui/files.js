'use strict'
let pane='files', order='name', direction=1
let dragSession=null, dragCount=0, highlighted=null

function clearDrag(){
  highlighted?.classList.remove('dropTarget')
  highlighted=null
  $('dropHint').hidden=true
}
function destinationAt(point) {
  const s=active
  if(!s?.target)return {error:'请先切换到 SSH 会话，再拖入远程目录'}
  if(s!==dragSession)return {error:'会话已切换，请重新拖入文件'}
  if(s.state!=='online'||!s.path)return {error:'请等待远程目录加载完成'}
  if(s.busy)return {error:'文件操作进行中，请稍后再拖入'}
  if(document.querySelector('dialog[open]'))return {error:'请先关闭对话框'}
  // Wry reports physical pixels relative to WebView2. DOM hit testing uses CSS pixels.
  const el=document.elementFromPoint(point[0]/devicePixelRatio,point[1]/devicePixelRatio)
  const folder=el?.closest('[data-destination]')
  if(folder)return {node:folder,path:folder.dataset.destination}
  const area=el?.closest('#files .table,#crumbs,#terminals')
  if(area)return {node:area,path:s.path}
  return {error:'请拖到 SSH 终端、远程文件列表或目标文件夹'}
}
window.fileDrag=({phase,point,count,token})=>{
  if(phase==='enter')dismissMenu()
  if(phase==='leave'){clearDrag();dragSession=null;return}
  if(phase==='enter'||!dragSession)dragSession=active
  if(count!==undefined)dragCount=count
  const {error,node,path}=destinationAt(point)
  if(phase==='drop'){
    clearDrag()
    dragSession=null
    if(error||!dragCount){
      post(null,'fileDrop',{token,path:null})
      toast(error||'未收到文件，请从资源管理器重新拖入')
      return
    }
    active.busy=true
    active.action='upload'
    active.fileError=''
    fileControls()
    post(active,'fileDrop',{token,path,current:active.path})
    return
  }
  if(highlighted!==node){
    highlighted?.classList.remove('dropTarget')
    highlighted=node
    node?.classList.add('dropTarget')
  }
  const hint=$('dropHint')
  hint.classList.toggle('invalid',!!error)
  const terminal=node===$('terminals')
  hint.classList.toggle('terminalDrop',terminal)
  hint.textContent=error||('松开上传 '+dragCount+' 项到 '+(terminal?'文件管理当前目录 ':'')+(path||'远程主目录')+'（包含子目录）')
  hint.style.bottom=Math.max(38,innerHeight-$(terminal?'commandBar':'dock').getBoundingClientRect().top+9)+'px'
  hint.hidden=false
}
const sep = s => s.target?'/':'\\'
const childPath = (s,name) => s.path+(s.path.endsWith(sep(s))?'':sep(s))+name
function segments(s) {
  const parts=s.path.split(sep(s)).filter(Boolean)
  const root=s.target?'/':(parts.shift()||'C:')+'\\'
  return [root,...parts.map((_,i)=>root+parts.slice(0,i+1).join(sep(s)))]
}
function fileRequest(s,action,opts={}){
  if(s.busy||s.state!=='online')return
  if(s===active)dismissMenu()
  s.busy=true
  s.fileError=''
  s.action=action
  post(s,'files',{request:{action,...opts}})
  if(s===active)fileControls()
}
function browse(path,back=false){
  if(active.busy)return
  active.goingBack=back
  fileRequest(active,'list',{path})
}
function fileControls(){
  const s=active, blocked=s.busy||s.state!=='online'
  $('back').disabled=blocked||!s.back.length
  $('parent').disabled=blocked||segments(s).length<=1
  $('home').disabled=$('refresh').disabled=blocked
  $('download').hidden=$('uploadFolder').hidden=$('upload').hidden=pane!=='files'||!s.target
  $('mkdir').hidden=pane!=='files'
  $('addSnippet').hidden=pane!=='snippets'
  $('mkdir').disabled=$('uploadFolder').disabled=$('upload').disabled=blocked||!s.path
  $('download').disabled=blocked||!s.selected||s.selected.link
  const p=s.progress
  $('count').textContent=p?.action==='upload'?'已上传 '+p.uploaded+' 个文件'+(p.total?' · 当前文件 '+Math.floor(p.done/p.total*100)+'%':''):
    s.busy?'文件操作中…':s.path?s.entries.length+' 项':''
}
const conflictDialog=$('uploadConflict')
let questionSession=null
function clearUploadQuestion(s){
  s.uploadQuestion=null
  if(questionSession===s&&conflictDialog.open)conflictDialog.close('cancel')
}
function showUploadQuestion(){
  if(questionSession||document.querySelector('dialog[open]'))return
  const s=[...sessions.values()].find(item=>item.uploadQuestion&&item.state==='online')
  if(!s)return
  questionSession=s
  const file=s.uploadQuestion
  const details=(size,time)=>[size==null?'大小未知':bytes(size),time?formatDate(time):''].filter(Boolean).join(' · ')
  $('conflictHost').textContent='上传至 '+s.target.user+'@'+s.target.host+':'+(s.target.port||22)
  $('conflictLocal').textContent=file.local
  $('conflictRemote').textContent=file.path
  $('localDetails').textContent=details(file.localSize,file.localTime)
  $('remoteDetails').textContent=details(file.remoteSize,file.remoteTime)
  $('conflictAll').checked=false
  conflictDialog.returnValue='cancel'
  conflictDialog.showModal()
  $('skipUpload').focus()
}
$('cancelUpload').onclick=()=>conflictDialog.close('cancel')
$('skipUpload').onclick=()=>conflictDialog.close('skip')
$('replaceUpload').onclick=()=>conflictDialog.close('overwrite')
conflictDialog.onclose=()=>{
  const s=questionSession
  questionSession=null
  if(!s?.uploadQuestion||sessions.get(s.id)!==s||s.state!=='online')return
  const {token}=s.uploadQuestion
  s.uploadQuestion=null
  const choice=conflictDialog.returnValue
  post(s,'uploadDecision',{token,choice,applyAll:choice!=='cancel'&&$('conflictAll').checked})
}
document.addEventListener('close',()=>setTimeout(showUploadQuestion,0),true)
function handleFile(s,kind,value){
  switch(kind){
    case 'listing':
      if(s===active)dismissMenu()
      if(s.path!==value.path) {
        if(s.goingBack)s.back.pop()
        else if(s.path)s.back.push(s.path)
        s.filter=''
        if(s===active)$('filter').value=''
      }
      s.goingBack=false
      s.path=value.path
      s.entries=value.entries
      s.selected=null
      if(s===active)renderFiles()
      break
    case 'fileError':
      s.fileError=value
      s.busy=false
      if(s.action==='saveEdit'&&s.editing)s.editEvent={kind:'editText',value:{...s.editing,error:value}}
      if(s.action==='importEdit'&&s.externalPath)s.editEvent={kind:'externalEdit',value:s.externalPath}
      s.goingBack=false
      if(s.progress)endTransfer(s,'失败')
      if(active===s){toast(value);renderFiles()}
      break
    case 'fileNotice':toast(value);break
    case 'editorChosen':
    case 'editText':
    case 'externalEdit':s.editEvent={kind,value};break
    case 'preview':
      if(s===active)modal('文本预览',`<div class="tiny">${esc(value.path)}</div><pre>${esc(value.text)}</pre>`,'关闭',true)
      break
    case 'uploadStart':s.progress={...value,action:'upload',done:0};break
    case 'uploadConflict':s.uploadQuestion=value;showUploadQuestion();break
    case 'uploadCancelled':endTransfer(s,'已取消');break
    case 'uploadFolder':
      s.progress.folder=true
      endTransfer(s,value.created?'已创建':'已合并')
      break
    case 'uploadSkipped':
    case 'uploadFailed':
      s.progress={action:'upload',...s.progress,...value}
      endTransfer(s,kind==='uploadSkipped'?'跳过':'失败')
      break
    case 'uploadSummary':{
      const {uploaded,overwritten,cancelled,created,merged,skipped,failed}=value.summary
      const parts=['上传 '+uploaded+' 个文件']
      if(overwritten)parts.push('其中覆盖 '+overwritten+' 个')
      if(cancelled)parts.unshift('已取消剩余上传')
      if(created)parts.push('新建 '+created+' 个目录')
      if(merged)parts.push('合并 '+merged+' 个目录')
      if(skipped)parts.push('跳过 '+skipped+' 项')
      if(failed)parts.push('失败 '+failed+' 项')
      s.lastUpload=parts.join('，')+' · '+value.dir
      toast(s.lastUpload+((failed||skipped)?'，详见传输记录':''))
      break
    }
    case 'progress':s.progress={...s.progress,...value,action:s.action};break
    case 'complete':
      s.progress={...s.progress,done:value.total}
      endTransfer(s,value.overwritten?'已覆盖':'完成')
      if(s.action!=='upload')toast('传输完成 · '+value.name)
      break
    case 'fileIdle':
      s.busy=false
      if(s.action==='cancelEdit'||(s.action==='saveEdit'&&!s.fileError))s.editing=s.externalPath=null
      if(s===active)resumeEditor(s)
      break
  }
  if(s===active){fileControls();scheduleTransfers()}
}
function endTransfer(s,status) {
  s.transfers.push({...s.progress,status})
  s.progress=null
  if(s===active)scheduleTransfers()
}
let transferFrame
function scheduleTransfers(){
  if(pane!=='transfers'||transferFrame)return
  transferFrame=requestAnimationFrame(()=>{transferFrame=null;renderTransfers()})
}
function renderTransfers(){
  if(pane!=='transfers')return
  const limit=active.transferLimit||100
  const list=active.transfers.slice(-limit).reverse()
  if(active.progress)list.unshift(active.progress)
  const summary=active.lastUpload?'<div class="transferSummary">上次上传 · '+esc(active.lastUpload)+'</div>':''
  const rows=list.map(t=>`<div class="record">${icon(t.folder?'Folder':t.action==='upload'?'Upload':'Download')}
    <div><div class="elide" title="${esc(t.name)}">${esc(t.name)}</div><div class="tiny elide" title="${esc(t.dir)}">${t.folder?'目录':t.action==='upload'?'上传':t.action==='archive'?'打包传输':'下载'}${t.total==null?'':' · '+bytes(t.total)}${t.dir?' · '+esc(t.dir):''}</div>
    ${t.reason?'<div class="tiny '+(t.status==='跳过'?'skip':'failure')+'">'+esc(t.reason)+'</div>':''}</div>
    ${t.status||(t.total==null?(t.done?bytes(t.done):'准备中'):bytes(t.done)+' / '+bytes(t.total))}</div>`).join('')
  const more=active.transfers.length>limit?'<button id="olderTransfers">显示更早的记录</button>':''
  $('transfers').innerHTML=summary+(rows||'<div class="empty">当前会话暂无传输记录</div>')+more
  if(more)$('olderTransfers').onclick=()=>{active.transferLimit=limit+100;renderTransfers()}
}
function pathButton(parent,text,path,img='',selected=false){
  const btn=document.createElement('button')
  if(selected)btn.className='active'
  btn.dataset.destination=path
  btn.title=path||'主目录'
  btn.innerHTML=(img?icon(img,img==='Folder'?'folder':''):'')+`<span class="elide">${esc(text)}</span>`
  btn.onclick=()=>browse(path)
  parent.append(btn)
}
function renderFiles(){
  const s=active,crumbs=$('crumbs')
  crumbs.replaceChildren()
  const paths=segments(s)
  if(s.path)paths.forEach((path,i)=>{
    if(i)crumbs.insertAdjacentHTML('beforeend',icon('ChevronRight'))
    pathButton(crumbs,i?path.split(sep(s)).at(-1):path,path)
  })
  crumbs.scrollLeft=crumbs.scrollWidth
  renderTree()
  fileControls()
  renderEntries()
}
function renderTree(){
  const s=active,tree=$('tree'),paths=segments(s)
  tree.innerHTML='<div class="tiny">快速访问</div>'
  pathButton(tree,'主目录','', 'House')
  if(s.target)pathButton(tree,'根目录','/','HardDrive',s.path==='/')
  else {
    const drives=localStats.stats?.disks.map(d=>d[0])||[paths[0]]
    for(const d of drives)pathButton(tree,d,d,'HardDrive',s.path===d)
  }
  const dirs=s.entries.filter(f=>f.dir).sort((a,b)=>a.name.localeCompare(b.name,'zh-CN'))
  if(dirs.length){
    tree.insertAdjacentHTML('beforeend','<div class="subset tiny">当前目录</div>')
    for(const f of dirs.slice(0,120))pathButton(tree,f.name,childPath(s,f.name),'Folder')
  }
}
function describe(f) {
  if(f.dir)return ['Folder','文件夹']
  if(f.link)return ['ArrowUpRight','符号链接']
  const ext=f.name.includes('.')?f.name.split('.').at(-1).toLowerCase():''
  if(['rs','java','py','c','js','ts','html','css','go','sh','bat','ps1'].includes(ext))return ['FileCode',ext.toUpperCase()+' 文件']
  if(['jpg','jpeg','svg','png','webp','gif'].includes(ext))return ['FileImage','图片']
  if(['zip','rar','7z','tar','gz'].includes(ext))return ['FileArchive','压缩文件']
  if(['json','xml','yaml','toml','ini'].includes(ext))return ['FileJson','配置文件']
  return ['FileText',ext?ext.toUpperCase()+' 文件':'文件']
}
const collator=new Intl.Collator('zh-CN',{numeric:true,sensitivity:'base'})
function compare(a,b){
  if(a.dir!==b.dir)return a.dir?-1:1
  if(order==='type')return direction*collator.compare(describe(a)[1],describe(b)[1])
  if(order==='name')return direction*collator.compare(a.name,b.name)
  return direction*(a[order]-b[order])
}
function formatDate(time) {
  if(!time)return '—'
  const d=new Date(time*1000)
  const pad=n=>String(n).padStart(2,'0')
  return `${d.getFullYear()}-${pad(d.getMonth()+1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`
}
function openEntry(f) {
  const s=active,path=childPath(s,f.name)
  if(f.dir||f.link)browse(path)
  else editFile(s,f)
}
function renderEntries(){
  const s=active,entries=$('entries')
  const filtered=s.entries.filter(f=>f.name.toLowerCase().includes(s.filter.toLowerCase())).sort(compare)
  for(const btn of all('[data-by]')){
    btn.querySelector('svg')?.remove()
    if(btn.dataset.by===order)btn.insertAdjacentHTML('beforeend',icon(direction===1?'ChevronUp':'ChevronDown'))
  }
  entries.replaceChildren()
  entries.parentElement.onscroll=null
  entries.parentElement.scrollTop=0
  if(!filtered.length) {
    entries.innerHTML=`<div class="empty">${esc(!s.path?(s.fileError||(s.state==='closed'?'已断开连接':'正在打开目录…')):s.filter?'没有匹配的文件':'此目录为空')}</div>`
    return
  }
  let cursor=0
  function more(){
    const frag=document.createDocumentFragment()
    for(const f of filtered.slice(cursor,cursor+180)){
      const [img,type]=describe(f)
      const row=document.createElement('div')
      row.className='fileRow'+(s.selected===f?' selected':'')
      row.fileEntry=f
      if(f.dir)row.dataset.destination=childPath(s,f.name)
      row.title=f.dir||f.link?'双击进入目录':'双击编辑 UTF-8 文本'
      row.innerHTML=`<span>${icon(img,f.dir?'folder':'')}<span class="elide" title="${esc(f.name)}">${esc(f.name)}</span></span>
        <span>${f.dir?'—':bytes(f.size)}</span><span>${esc(type)}</span><span>${formatDate(f.modified)}</span>
        <span>${esc(f.mode)||'—'}</span><button class="rowAction" title="复制完整路径">${icon('Copy')}</button>`
      row.onclick=()=>{
        entries.querySelector('.selected')?.classList.remove('selected')
        row.classList.add('selected')
        s.selected=f
        fileControls()
      }
      row.ondblclick=e=>{if(!e.target.closest('button'))openEntry(f)}
      row.querySelector('button').onclick=()=>copyText(childPath(s,f.name))
      frag.append(row)
    }
    entries.append(frag)
    cursor+=180
  }
  more()
  entries.parentElement.onscroll=e=>{
    const table=e.target
    if(cursor<filtered.length&&table.scrollTop+table.clientHeight>table.scrollHeight-250)more()
  }
}
for(const btn of all('[data-by]'))btn.onclick=()=>{
  direction=order===btn.dataset.by?-direction:1
  order=btn.dataset.by
  renderEntries()
}
$('filter').oninput=()=>{active.filter=$('filter').value;active.selected=null;fileControls();renderEntries()}
$('refresh').onclick=()=>browse(active.path)
$('parent').onclick=()=>browse(segments(active).at(-2))
$('back').onclick=()=>browse(active.back.at(-1),true)
$('home').onclick=()=>browse('')
$('home').dataset.destination=''
$('crumbs').onclick=e=>{
  if(e.target.closest('button'))return
  $('crumbs').hidden=true
  $('path').hidden=false
  $('path').value=active.path
  $('path').focus()
  $('path').select()
}
$('path').onblur=()=>{$('path').hidden=true;$('crumbs').hidden=false}
$('path').onkeydown=e=>{
  if(e.key==='Enter'){browse($('path').value);$('path').blur()}
  if(e.key==='Escape')$('path').blur()
}
$('mkdir').onclick=async()=>{
  const s=active
  if(await modal('新建文件夹','<label>文件夹名称<input id="dirname" required maxlength="240" autocomplete="off"></label>','创建'))
    fileRequest(s,'mkdir',{path:s.path,name:$('dirname').value})
}
$('upload').onclick=()=>fileRequest(active,'upload',{path:active.path})
$('uploadFolder').onclick=()=>fileRequest(active,'upload',{path:active.path,folders:true})
$('download').onclick=()=>fileRequest(active,'download',{path:childPath(active,active.selected.name)})
for(const btn of all('[data-pane]'))btn.onclick=()=>{
  pane=btn.dataset.pane
  all('.pane').forEach(el=>el.hidden=el.id!==pane)
  all('[data-pane]').forEach(el=>el.classList.toggle('active',el===btn))
  fileControls()
  renderTransfers()
}
const snippets=read('snippets',[
  ['当前目录','pwd'],['主机名','hostname'],['当前用户','whoami'],['Linux · 磁盘空间','df -h'],['PowerShell · 运行中的进程','Get-Process']
])
function renderSnippets(){
  $('snippets').innerHTML=snippets.map(([title,cmd],i)=>`<div class="record">${icon('SquareTerminal')}<div>${esc(title)}<code>${esc(cmd)}</code></div><button data-use="${i}">填入命令栏</button><button data-del="${i}" title="删除命令">${icon('Trash2')}</button></div>`).join('')||'<div class="empty">点击右上角添加命令</div>'
  for(const b of all('[data-use]'))b.onclick=()=>populate(snippets[b.dataset.use][1])
  for(const b of all('[data-del]'))b.onclick=async()=>{
    if(await modal('删除命令','<p>从常用命令中删除此项？</p>','删除')){
      snippets.splice(+b.dataset.del,1);save('snippets',snippets);renderSnippets()
    }
  }
}
$('addSnippet').onclick=async()=>{
  if(await modal('添加常用命令','<label>名称<input id="snipName" required maxlength="60"></label><label>命令<input id="snipCode" required autocomplete="off"></label><p class="tiny">命令以明文保存在本机，请勿填写密码等敏感信息。</p>','添加')){
    snippets.push([$('snipName').value,$('snipCode').value]);save('snippets',snippets);renderSnippets()
  }
}
renderSnippets()
