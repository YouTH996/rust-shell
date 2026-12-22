'use strict'
const $ = id => document.getElementById(id)
const all = selector => [...document.querySelectorAll(selector)]
const icon = (name, cls='') => `<svg aria-hidden="true" class="${cls}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${icons[name]||''}</svg>`
const esc = text => String(text??'').replace(/[&<>"']/g, c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))
const read = (key, fallback) => {try {return JSON.parse(localStorage.getItem(key))??fallback} catch {return fallback}}
const save = (key, value) => {try {localStorage.setItem(key,JSON.stringify(value));return true} catch {toast('无法保存本地设置');return false}}
const sessions = new Map()
const localStats = {samples:[]}
const preferences = read('settings',{font:15,palette:'navy',cursor:'block'})
let serial=0, active, toastTimer
const post = (s,op,data={}) => window.ipc.postMessage(JSON.stringify({id:s?.id||0,op,...data}))
const size = s => ({cols:s.term.cols,rows:s.term.rows})
const colors = {navy:['#101c30','#1c2c45'],black:['#101215','#22262c'],forest:['#102624','#1d3937']}
const theme = () => ({
  background:colors[preferences.palette][0],foreground:'#e0e9f8',cursor:'#a3d0ff',cursorAccent:'#15233b',
  selectionBackground:'#477bc376',blue:'#65a6ff',cyan:'#58ccdf',green:'#57d5a4',red:'#ff8289',yellow:'#f7cb77',
  brightBlack:'#8397b6',brightBlue:'#8cbaff',brightCyan:'#7de2ec',brightGreen:'#74e5b8',brightRed:'#ff9aa4'
})
function toast(message) {
  $('toast').textContent=message
  $('toast').hidden=false
  clearTimeout(toastTimer)
  toastTimer=setTimeout(()=>$('toast').hidden=true,3600)
}
async function copyText(text) {
  if (!text) return toast('请先选择内容')
  try {await navigator.clipboard.writeText(text);toast('已复制')} catch {toast('无法访问剪贴板，请使用 Ctrl+C')}
}
function modal(title,body,ok='确定',wide=false) {
  const dialog=$('modal')
  if (dialog.open||$('uploadConflict').open) return Promise.resolve(false)
  $('modalTitle').textContent=title
  $('body').innerHTML=body
  $('ok').textContent=ok
  $('cancel').hidden=ok==='关闭'
  dialog.classList.toggle('wide',wide)
  dialog.returnValue=''
  $('modalForm').onsubmit=e=>{e.preventDefault();dialog.close('ok')}
  dialog.showModal()
  $('body').querySelector('input,select')?.focus()
  return new Promise(resolve=>dialog.onclose=()=>resolve(dialog.returnValue==='ok'))
}
all('[data-i]').forEach(el=>el.insertAdjacentHTML('afterbegin',icon(el.dataset.i)))
all('[data-dismiss]').forEach(el=>el.onclick=()=>el.closest('dialog').close())
function renderTabs() {
  $('tabs').replaceChildren()
  for (const s of sessions.values()) {
    const el=document.createElement('div')
    el.className='tab'+(s===active?' active':'')
    el.title=s.target? s.target.user+'@'+s.target.host:s.title
    el.innerHTML=icon(s.target?'Server':'SquareTerminal')+`<span>${esc(s.title)}</span><i class="dot ${s.state}"></i><button title="关闭会话">${icon('X')}</button>`
    el.onclick=()=>select(s)
    el.querySelector('button').onclick=e=>{e.stopPropagation();closeSession(s)}
    $('tabs').append(el)
  }
  $('tabs').querySelector('.active')?.scrollIntoView({block:'nearest',inline:'nearest'})
}
function fit() {
  if (!active) return
  active.fit.fit()
  $('dimensions').textContent=active.term.cols+' × '+active.term.rows
}
function refreshStatus() {
  const s=active, p=s.target
  $('status').innerHTML=`<i class="dot ${s.state}"></i>${({waiting:'连接中',online:'已连接',closed:'已断开'})[s.state]}`
  $('endpoint').textContent=p?`SSH  ·  ${p.user}@${p.host}:${p.port}`:'本地终端  ·  Windows PowerShell'
  $('line').disabled=$('send').disabled=s.state!=='online'
  $('line').placeholder=s.state==='closed'?'会话已结束，按 Enter 重新连接':'输入命令，按 Enter 执行'
  $('history').disabled=!s.history.length
  $('historyList').hidden=true
  $('line').value=s.draft
  renderTabs()
  showMetrics()
  fileControls()
}
function select(s) {
  dismissMenu()
  if(active) active.draft=$('line').value
  active=s
  for(const tab of sessions.values()) tab.el.hidden=tab!==s
  $('searchBar').hidden=true
  $('path').hidden=true
  $('crumbs').hidden=false
  $('filter').value=s.filter
  refreshStatus()
  fit()
  renderFiles()
  renderTransfers()
  s.term.focus()
  resumeEditor(s)
}
function start(target=null) {
  const id=++serial
  const el=document.createElement('div')
  el.className='terminalHost'
  $('terminals').append(el)
  const term=new Terminal({
    fontFamily:'"Cascadia Mono", Consolas, "Microsoft YaHei UI", monospace',fontSize:preferences.font,lineHeight:1.2,
    scrollback:8000,cursorBlink:true,cursorStyle:preferences.cursor,theme:theme(),allowProposedApi:false,
    windowsPty:target?undefined:{backend:'conpty',buildNumber:22621}
  })
  const s={id,el,term,target:target?{...target}:null,fit:new FitAddon.FitAddon(),search:new SearchAddon.SearchAddon(),
    state:'waiting',title:target?(target.alias||target.host):'PowerShell',history:[],draft:'',filter:'',samples:[],
    path:'',entries:[],back:[],selected:null,transfers:[],busy:false,monitorError:target&&!target.monitor?'已关闭远程监控':''}
  if (s.target) delete s.target.password
  sessions.set(id,s)
  term.loadAddon(s.fit)
  term.loadAddon(s.search)
  term.open(el)
  term.onData(data=>{
    if(s.state==='closed' && data==='\r') return reconnect(s)
    if(s.state==='online') post(s,'input',{data})
  })
  term.onResize(dims=>{if(s.started) post(s,'resize',{size:dims})})
  term.attachCustomKeyEventHandler(e=>{
    if (e.ctrlKey && e.shiftKey && ['KeyT','KeyF','KeyW','KeyC','KeyV'].includes(e.code)) return false
    if (e.ctrlKey && e.code==='KeyC' && term.hasSelection()) {
      if(e.type==='keydown')copyText(term.getSelection())
      return false
    }
    return true
  })
  select(s)
  s.started=true
  post(s,'start',{target,size:size(s)})
  if(target) target.password=''
}
function reconnect(s) {
  if(s.target) openConnection(s.target)
  else start()
  if(!s.target) closeSession(s)
}
async function closeSession(s) {
  if(s.state==='online' && (s.target||s.progress)) {
    if(!await modal('断开连接',`<p>关闭 ${esc(s.title)} 的终端及文件传输？</p>`,'断开'))return
  }
  post(s,'close')
  sessions.delete(s.id)
  s.term.dispose()
  s.el.remove()
  if(!sessions.size) start()
  else if(active===s) select([...sessions.values()].at(-1))
  else renderTabs()
}
const verifications=[]
async function promptNext() {
  if(!verifications.length || document.querySelector('dialog[open]'))return
  const [s,value]=verifications.shift()
  if(s.state!=='waiting'||!sessions.has(s.id))return promptNext()
  const accept=await modal('验证 SSH 主机',`<p>首次连接 ${esc(value.host)}。请通过可信渠道核对 ${esc(value.algorithm)} 指纹，确认后将保存到本机。</p><code>${esc(value.fingerprint)}</code>`,'信任并继续')
  post(s,'trust',{accept})
}
for(const dialog of all('dialog'))dialog.addEventListener('close',()=>setTimeout(promptNext,0))
window.receive=({id,kind,value})=>{
  if(kind==='passwordForgotten'){finishForgetting(value);return}
  if(kind==='key'){$('key').value=value;return}
  const s=id===0?localStats:sessions.get(id)
  if(!s)return
  if(kind==='stats'||kind==='monitorError') {
    if(kind==='stats') {
      const drivesChanged=!id&&active&&!active.target&&active.path&&JSON.stringify(value.disks.map(d=>d[0]))!==JSON.stringify(s.stats?.disks.map(d=>d[0]))
      s.stats=value
      if(drivesChanged)renderTree()
      s.samples.push([value.up,value.down])
      if(s.samples.length>30)s.samples.shift()
    } else s.monitorError=value
    if(active && (active===s || (!active.target && !id)))showMetrics()
    return
  }
  switch(kind){
    case 'passwordSaved':
    case 'passwordMissing':
    case 'passwordError':passwordResult(s,kind,value);break
    case 'verify': verifications.push([s,value]);promptNext();break
    case 'data':s.term.write(Uint8Array.from(atob(value),c=>c.charCodeAt(0)));break
    case 'ready':
      s.state='online'
      if(s.target)recordConnection(s.target)
      if(active===s)refreshStatus();else renderTabs()
      fileRequest(s,'list',{path:''})
      break
    case 'closed':
      if(s===active)dismissMenu()
      s.state='closed'
      clearUploadQuestion(s)
      s.busy=false
      s.term.writeln('\r\n\x1b[38;5;209m'+(value||'会话已结束').replace(/[\x00-\x1f\x7f-\x9f]/g,' ')+'\x1b[0m')
      s.term.writeln('\x1b[90m按 Enter 重新连接\x1b[0m')
      if(s.progress)endTransfer(s,'中断')
      if(active===s)refreshStatus();else renderTabs()
      break
    default:handleFile(s,kind,value)
  }
}
$('copy').onclick=()=>copyText(active.term.getSelection())
$('paste').onclick=async()=>{
  const s=active
  try {
    const text=await navigator.clipboard.readText()
    if(/[\r\n]/.test(text)&&!await modal('粘贴多行内容','<p>内容中有换行符，粘贴后可能立即执行命令。</p><pre>'+esc(text.slice(0,1200))+'</pre>','继续粘贴'))return
    s.term.paste(text)
    s.term.focus()
  }catch{toast('请使用 Ctrl+V 粘贴')}
}
$('clear').onclick=()=>{active.term.clear();active.term.focus()}
$('find').onclick=()=>{$('searchBar').hidden=false;$('query').focus();$('query').select()}
$('endFind').onclick=()=>{$('searchBar').hidden=true;active.term.focus()}
function search(next=true){
  if (!$('query').value)return
  if(!active.search[next?'findNext':'findPrevious']($('query').value))toast('未找到匹配内容')
}
$('searchBar').onsubmit=e=>{e.preventDefault();search()}
$('prev').onclick=()=>search(false)
$('line').oninput=()=>active.draft=$('line').value
$('commandBar').onsubmit=e=>{
  e.preventDefault()
  const s=active, data=$('line').value
  if(!data.trim()||s.state!=='online')return
  post(s,'input',{data:data+'\r'})
  s.history=[data,...s.history.filter(v=>v!==data)].slice(0,60)
  s.draft=$('line').value=''
  $('history').disabled=false
  s.term.focus()
}
function populate(line){active.draft=$('line').value=line;$('line').focus()}
$('history').onclick=()=>{
  const list=$('historyList')
  list.hidden=!list.hidden
  list.replaceChildren()
  for(const cmd of active.history){
    const btn=document.createElement('button')
    btn.textContent=cmd
    btn.onclick=()=>{populate(cmd);list.hidden=true}
    list.append(btn)
  }
}
document.addEventListener('pointerdown',e=>{if(!e.target.closest('#history,#historyList'))$('historyList').hidden=true})
document.addEventListener('keydown',e=>{
  if(document.querySelector('dialog[open]'))return
  if(e.key==='Escape'){$('historyList').hidden=true;$('endFind').click()}
  if(e.ctrlKey&&e.shiftKey){
    const cmd={KeyT:'addLocal',KeyC:'copy',KeyV:'paste',KeyF:'find'}[e.code]
    if(cmd){e.preventDefault();$(cmd).click()}
    if(e.code==='KeyW'){e.preventDefault();closeSession(active)}
  }
})
function toggleSide(){document.body.classList.toggle('noSide')}
function toggleDock(){
  const hidden=document.querySelector('main').classList.toggle('collapsed')
  $('maximize').innerHTML=icon(hidden?'Minimize2':'Maximize2')
  $('maximize').title=hidden?'还原终端':'展开终端'
}
$('hideSide').onclick=$('showSide').onclick=toggleSide
$('hideDock').onclick=$('toggleDock').onclick=$('maximize').onclick=toggleDock
for (const id of ['sideSizer','dockSizer']) {
  const el=$(id)
  el.onpointerdown=e=>{
    el.setPointerCapture(e.pointerId)
    el.onpointermove=evt=>{
      if(id==='sideSizer')document.documentElement.style.setProperty('--side',Math.min(Math.max(evt.clientX,225),innerWidth*.36)+'px')
      else document.documentElement.style.setProperty('--panel',Math.min(Math.max((innerHeight-evt.clientY-27)/(innerHeight-77)*100,23),70)+'%')
    }
    el.onlostpointercapture=()=>el.onpointermove=null
  }
}
new ResizeObserver(fit).observe($('terminals'))
function styleTerminal(){
  document.documentElement.style.setProperty('--dark',colors[preferences.palette][0])
  document.documentElement.style.setProperty('--bar',colors[preferences.palette][1])
  for(const s of sessions.values()){
    s.term.options.fontSize=preferences.font
    s.term.options.theme=theme()
    s.term.options.cursorStyle=preferences.cursor
  }
  fit()
}
$('settings').onclick=async()=>{
  const answer=modal('终端设置',`<label>字体大小<input id="font" type="number" min="11" max="26" required value="${preferences.font}"></label>
  <label>配色<select id="palette"><option value="navy">深海蓝</option><option value="black">石墨黑</option><option value="forest">松林绿</option></select></label>
  <label>光标<select id="cursor"><option value="block">方块</option><option value="bar">竖线</option><option value="underline">下划线</option></select></label>
  <p class="tiny">RustShell 0.1.6 · Ctrl+Shift+T 新建终端 · Ctrl+Shift+F 查找</p>`,'保存')
  $('palette').value=preferences.palette
  $('cursor').value=preferences.cursor
  if(await answer){
    Object.assign(preferences,{font:Number($('font').value),palette:$('palette').value,cursor:$('cursor').value})
    save('settings',preferences)
    styleTerminal()
  }
}
document.addEventListener('DOMContentLoaded',()=>{styleTerminal();start()})
