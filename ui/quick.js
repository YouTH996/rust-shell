'use strict'

// Older profiles have no stable identifier. Never put a password or a copy
// of the connection settings in the recently used list.
function ensureProfileIds(){
  let changed=false
  for(const p of profiles)if(!p.profileId){p.profileId=randomId();changed=true}
  if(changed)save('profiles',profiles)
}
ensureProfileIds()
const recentLimit=20
let recentIds=read('recentConnectionIds',[])
const quick=$('quick'),quickFilter=$('quickFilter'),quickToggle=$('quickToggle')
function setRecents(ids){
  recentIds=ids.slice(0,recentLimit)
  save('recentConnectionIds',recentIds)
  if(!quick.hidden)renderQuick()
}
function removeRecent(id){
  if(recentIds.includes(id))setRecents(recentIds.filter(v=>v!==id))
}
function recordConnection(target){
  if(!target?.profileId)return
  const p=profiles.find(item=>item.profileId===target.profileId)
  if(!sameAccount(p,target))return
  // Reusing another profile for the same SSH account moves that account to the top.
  const others=recentIds.filter(id=>{
    const other=profiles.find(item=>item.profileId===id)
    return other&&!sameAccount(other,p)
  })
  setRecents([p.profileId,...others])
}
function hideQuick(restore=false){
  if(quick.hidden)return
  quick.hidden=true
  quickToggle.setAttribute('aria-expanded','false')
  if(restore)active?.term.focus()
}
function placeQuick(){
  const rect=quickToggle.getBoundingClientRect()
  quick.style.left=Math.max(8,Math.min(rect.left,innerWidth-quick.offsetWidth-8))+'px'
  quick.style.top=rect.bottom+5+'px'
}
function quickConnect(id,edit=false){
  const p=profiles.find(item=>item.profileId===id)
  if(!p){renderQuick();return}
  hideQuick()
  if(!edit&&p.passwordSaved&&p.passwordId&&!p.key)start({...p,password:''})
  else openConnection(p)
}
function quickRow(p,recent){
  const row=document.createElement('div')
  row.className='quickRow'
  const address=(p.host.includes(':')?'['+p.host+']':p.host)+':'+p.port
  const automatic=p.passwordSaved&&p.passwordId&&!p.key
  row.innerHTML=`<button class="quickEntry" type="button">
    <i>${icon('Server')}</i><span class="quickName"><b class="elide">${esc(p.alias||p.host)}</b><small class="elide">${esc(address)}</small></span>
    <span class="quickUser elide">${esc(p.user)}</span>
    ${icon(automatic?'Zap':p.key?'FileKey':'KeyRound','quickMode')}</button>
    <button class="quickEdit" aria-label="编辑连接" title="编辑连接">${icon('Pencil')}</button>`
  const entry=row.querySelector('.quickEntry')
  entry.title=(automatic?'直接连接':'填写连接信息')+' · '+p.user+'@'+address
  entry.onclick=()=>quickConnect(p.profileId)
  row.querySelector('.quickEdit').onclick=()=>quickConnect(p.profileId,true)
  if(recent){
    const remove=document.createElement('button')
    remove.title='从最近使用中移除'
    remove.setAttribute('aria-label',remove.title)
    remove.innerHTML=icon('X')
    remove.onclick=()=>removeRecent(p.profileId)
    row.append(remove)
  }
  return row
}
function renderQuick(){
  const q=quickFilter.value.trim().toLowerCase()
  const result=$('quickResults')
  const match=p=>p&&[p.alias,p.host,p.user,p.port,p.user+'@'+p.host].join(' ').toLowerCase().includes(q)
  const recent=recentIds.map(id=>profiles.find(p=>p.profileId===id)).filter(match)
  const saved=profiles.filter(p=>!recentIds.includes(p.profileId)&&match(p))
  result.replaceChildren()
  const group=(title,items,isRecent)=>{
    const head=document.createElement('div')
    head.className='quickGroup'
    head.textContent=title
    if(isRecent&&items.length){
      const clear=document.createElement('button')
      clear.textContent='清空'
      clear.title='清空所有最近使用记录'
      clear.onclick=async()=>{
        hideQuick()
        if(await modal('清空最近使用','<p>清空最近连接记录？已保存的连接、密码和当前会话都会保留。</p>','清空'))setRecents([])
        showQuick()
      }
      head.append(clear)
    }
    result.append(head)
    for(const p of items)result.append(quickRow(p,isRecent))
  }
  if(recent.length||!q)group('最近使用',recent,true)
  if(!recent.length&&(!q||!saved.length)){
    const empty=document.createElement('div')
    empty.className='quickEmpty'
    empty.textContent=q?'没有匹配的连接':'成功连接已保存的主机后，会在这里显示。'
    result.append(empty)
  }
  if(saved.length)group(recent.length?'其他已保存的连接':'已保存的连接',saved,false)
  result.scrollTop=0
}
function showQuick(){
  if(document.querySelector('dialog[open]'))return
  dismissMenu()
  $('historyList').hidden=true
  quickFilter.value=''
  renderQuick()
  quick.hidden=false
  quickToggle.setAttribute('aria-expanded','true')
  placeQuick()
  quickFilter.focus()
}
quickToggle.onclick=()=>quick.hidden?showQuick():hideQuick(true)
$('quickClose').onclick=()=>hideQuick(true)
$('quickNew').onclick=()=>{hideQuick();openConnection()}
$('addLocal').onclick=()=>{hideQuick();start()}
quickFilter.oninput=renderQuick
quick.onkeydown=e=>{
  if(e.isComposing)return
  if(e.key==='Escape'){hideQuick(true)}
  else if(e.key==='Enter'&&e.target===quickFilter){
    quick.querySelector('.quickEntry')?.click()
  }else if(e.key==='ArrowDown'||e.key==='ArrowUp'){
    const buttons=[quickFilter,...quick.querySelectorAll('.quickEntry')]
    const next=buttons.indexOf(e.target)+(e.key==='ArrowUp'?-1:1)
    buttons[(next+buttons.length)%buttons.length].focus()
  }else return
  e.preventDefault()
  e.stopPropagation()
}
function outsideQuick(e){
  if(!quick.hidden&&!quick.contains(e.target)&&!quickToggle.contains(e.target))hideQuick()
}
document.addEventListener('pointerdown',outsideQuick,true)
document.addEventListener('focusin',outsideQuick,true)
window.addEventListener('resize',()=>{if(!quick.hidden)placeQuick()})
window.addEventListener('blur',()=>hideQuick())
