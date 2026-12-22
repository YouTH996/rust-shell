'use strict'
function bytes(n,compact=false) {
  if(!Number.isFinite(n)||n<=0)return '0 B'
  const power=Math.max(0,Math.min(Math.floor(Math.log(n)/Math.log(1024)),5))
  const value=n/1024**power
  return +value.toFixed(value>=100||power===0?0:1)+(compact?'':' ')+['B','KB','MB','GB','TB','PB'][power]
}
const pct=n=>Math.max(0,Math.min(100,Number(n)||0))
function meter(label,percent,qty,color,img,show=true) {
  return `<div class="meter"><div class="label">${img?icon(img):''}<b title="${esc(label)}">${esc(label)}</b><span class="qty">${qty}</span>${show?'<strong>'+Math.round(percent)+'%</strong>':''}</div><div class="rail"><i style="--fill:${color};width:${pct(percent)}%"></i></div></div>`
}
let procSort=1
$('sortCpu').onclick=()=>{procSort=1;showMetrics()}
$('sortMem').onclick=()=>{procSort=2;showMetrics()}
$('copyHost').onclick=()=>copyText(active.target?.host||localStats.stats?.host)
function showMetrics(){
  const p=active.target, source=p?active:localStats, d=source.stats
  $('device').innerHTML=icon(p?'Server':'Monitor')
  $('hostname').textContent=p?(p.alias||p.host):(d?.host||'本地主机')
  $('platform').textContent=p?p.user+'@'+p.host:(d?.os||'Windows')
  $('platform').title=p?d?.os||'':$('platform').textContent
  const sec=d?.uptime||0, days=Math.floor(sec/86400)
  $('uptime').innerHTML=icon('Clock')+(d?'已运行 '+(days?days+' 天 ':'')+Math.floor(sec/3600%24)+' 小时 '+Math.floor(sec/60%60)+' 分钟':'等待主机信息')
  const reason=active.state==='closed'?'连接已断开':source.monitorError
  $('notice').hidden=!!d&&!reason
  $('notice').textContent=reason||'正在采集主机状态…'
  $('metrics').hidden=!$('notice').hidden
  if($('metrics').hidden)return
  const [used,total]=d.memory,[swap,allSwap]=d.swap
  $('resources').innerHTML=meter('CPU',d.cpu,'','#3478ef','Cpu')+
    meter('内存',used/total*100,bytes(used)+' / '+bytes(total),'#16b394','MemoryStick')+
    meter('交换区',allSwap?swap/allSwap*100:0,allSwap?bytes(swap)+' / '+bytes(allSwap):'未启用','#9675e8','Database')
  $('period').textContent=p?'每 3 秒':'每 2 秒'
  $('up').textContent=bytes(d.up,true)+'/s'
  $('down').textContent=bytes(d.down,true)+'/s'
  drawChart(source.samples)
  $('disks').innerHTML=d.disks.map(([name,used,total])=>meter(name,used/total*100,bytes(used)+' / '+bytes(total),used>total*.9?'#ee9a46':'#5993f6','',false)).join('')||'<div class="tiny">未获取到磁盘信息</div>'
  $('sortCpu').classList.toggle('active',procSort===1)
  $('sortMem').classList.toggle('active',procSort===2)
  $('sortCpu').textContent=procSort===1?'CPU ↓':'CPU'
  $('sortMem').textContent=procSort===2?'内存 ↓':'内存'
  const rows=procSort===2&&d.memory_processes?.length?d.memory_processes:d.processes
  $('procRows').innerHTML=rows.slice().sort((a,b)=>b[procSort]-a[procSort]).map(([n,cpu,mem])=>
    `<div class="procRow"><span title="${esc(n)}">${esc(n)}</span><span>${cpu.toFixed(1)}%</span><span>${bytes(mem,true)}</span></div>`).join('')
}
function drawChart(values){
  const highest=Math.max(1024,...values.flat())*1.15
  const series=['#ee993a','#397cf3'].map((color,j)=>{
    const coords=values.map((v,i)=>[(30-values.length+i)*300/29,71-v[j]/highest*70])
    const path='M'+coords.map(([x,y])=>x+','+y).join(' L')
    return `<defs><linearGradient id="n${j}" x1="0" x2="0" y1="0" y2="1"><stop stop-color="${color}" stop-opacity=".22"/><stop offset="100%" stop-color="${color}" stop-opacity=".02"/></linearGradient></defs>
      <path d="${path} V72 H${coords[0][0]} Z" fill="url(#n${j})"/><path d="${path}" fill="none" stroke="${color}" stroke-width="1.6" vector-effect="non-scaling-stroke" stroke-linejoin="round"/><circle cx="300" cy="${coords.at(-1)[1]}" r="2.7" fill="${color}"/>`
  })
  $('chart').innerHTML=`<svg viewBox="0 0 300 72" preserveAspectRatio="none">${series.join('')}</svg><small>${bytes(highest,true)}/s</small>`
}

const profiles=read('profiles',[])
let editing=-1
const pendingDeletes=new Map()
let deleteToken=0
const profileHost=()=>$('host').value.trim().replace(/^\[(.+)\]$/,'$1')
const sameAccount=(a,b)=>a&&b&&a.host===b.host&&a.user===b.user&&a.port===b.port
const randomId=()=>Array.from(crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,'0')).join('')
function profileError(message=''){
  $('profileError').hidden=!message
  $('profileError').textContent=message
}
function finishForgetting({token,error}){
  const finish=pendingDeletes.get(token)
  pendingDeletes.delete(token)
  finish?.(error)
}
function eraseCredential({host,user,port,passwordId}){
  return new Promise(resolve=>{
    const token=++deleteToken
    pendingDeletes.set(token,resolve)
    post(null,'forgetPassword',{profile:{host,user,port,passwordId},token})
  })
}
async function clearPassword(profile){
  if(!profile?.passwordId)return true
  const dialog=$('connection')
  dialog.inert=true
  const error=await eraseCredential(profile)
  dialog.inert=false
  if(error){profileError(error);return false}
  delete profile.passwordId
  delete profile.passwordSaved
  save('profiles',profiles)
  return true
}
function passwordResult(s,kind,value){
  if(kind==='passwordError'){toast(value);return}
  const p=profiles.find(p=>p.passwordId&&p.passwordId===s.target?.passwordId&&sameAccount(p,s.target))
  if(!p){
    // The profile may have been removed while SSH was authenticating.
    if(kind==='passwordSaved'&&s.target?.passwordId)eraseCredential(s.target).then(err=>{if(err)toast(err)})
    return
  }
  p.passwordSaved=kind==='passwordSaved'
  save('profiles',profiles)
  if($('connection').open&&profiles[editing]===p)passwordOptions()
  if(p.passwordSaved)toast('密码已保存到 Windows 凭据管理器')
}
function passwordOptions(){
  const p=profiles[editing],key=$('auth').value==='key',remember=$('remember').checked
  const match=sameAccount(p,{host:profileHost(),user:$('user').value.trim(),port:+$('port').value})
  const available=match&&p.passwordSaved&&p.passwordId
  const box=$('rememberPassword')
  $('passwordOption').hidden=key
  box.disabled=key||!remember
  if(box.disabled)box.checked=false
  $('forgetPassword').hidden=!available||key
  const reuse=available&&box.checked
  const reenter=available&&!reuse&&!key
  $('password').placeholder=reuse?'已保存，留空使用原密码，输入可更新':box.checked?'输入要保存的密码':reenter?'请重新输入本次连接的密码':'仅本次连接使用'
  $('password').required=!!(reenter||(box.checked&&!reuse))
  $('passwordHint').textContent=remember&&p?.passwordSaved&&!reuse?'保存此配置时将移除原密码。':
    key?'私钥口令仅用于本次连接。':!remember?'仅本次连接使用，不修改已保存的配置。':
    box.checked?'认证成功后，密码将保存到本机 Windows 凭据管理器。':'不保存密码，仅用于本次连接。'
}
for(const id of ['host','port','user'])$(id).addEventListener('input',()=>{
  if(profiles[editing]?.passwordId)$('rememberPassword').checked=false
  passwordOptions()
})
$('remember').onchange=$('rememberPassword').onchange=passwordOptions
$('forgetPassword').onclick=async()=>{
  const p=profiles[editing]
  if(!p?.passwordId||!await modal('清除已存密码','<p>移除此连接在 Windows 凭据管理器中的密码？连接配置会保留。</p>','清除'))return
  if(await clearPassword(p)){
    $('rememberPassword').checked=false
    $('password').value=''
    profileError()
    passwordOptions()
    $('password').focus()
  }
}
function loadProfile(item={},index=-1) {
  editing=index
  profileError()
  $('alias').value=item.alias||''
  $('host').value=item.host||''
  $('port').value=item.port||22
  $('user').value=item.user||''
  $('auth').value=item.key?'key':'password'
  $('key').value=item.key||''
  $('password').value=''
  $('capture').checked=item.monitor??true
  $('remember').checked=true
  $('auth').onchange()
  $('rememberPassword').checked=!!profiles[index]?.passwordSaved
  passwordOptions()
  $(item.host?'password':'host').focus()
}
function showProfiles(){
  $('saved').innerHTML=profiles.map((p,i)=>`<div class="profile"><button data-load="${i}" title="${esc(p.user+'@'+p.host)}">${icon('Server')}<span class="elide">${esc(p.alias||p.host)}</span></button><button title="移除配置" data-remove="${i}">${icon('X')}</button></div>`).join('')||'<div class="tiny">暂无已保存的连接</div>'
  for(const btn of all('[data-load]'))btn.onclick=()=>loadProfile(profiles[btn.dataset.load],+btn.dataset.load)
  for(const btn of all('[data-remove]'))btn.onclick=async()=>{
    const p=profiles[btn.dataset.remove]
    if(!await modal('移除配置','<p>从本机移除此连接配置及其已存密码？已打开的会话不会断开。</p>','移除'))return
    if(!await clearPassword(p))return
    profiles.splice(+btn.dataset.remove,1)
    removeRecent(p.profileId)
    save('profiles',profiles)
    loadProfile()
    showProfiles()
  }
}
function openConnection(p={}){
  showProfiles()
  $('connection').showModal()
  loadProfile(p,profiles.findIndex(q=>p.profileId?q.profileId===p.profileId&&sameAccount(p,q):p.passwordId?q.passwordId===p.passwordId:sameAccount(p,q)&&q.key===p.key))
}
$('connect').onclick=()=>openConnection()
$('reset').onclick=()=>loadProfile()
$('choose').onclick=()=>post(null,'chooseKey')
$('auth').onchange=()=>{
  $('keyRow').hidden=$('auth').value!=='key'
  $('passwordLabel').textContent=$('keyRow').hidden?'密码':'私钥口令（可选）'
  $('password').value=''
  $('rememberPassword').checked=false
  passwordOptions()
}
$('connection').onclose=()=>{$('password').value=''}
$('sshForm').onsubmit=async e=>{
  e.preventDefault()
  profileError()
  const p={alias:$('alias').value.trim(),host:profileHost(),port:+$('port').value,user:$('user').value.trim(),monitor:$('capture').checked,key:$('auth').value==='key'?$('key').value:''}
  if(!p.host||/[\s/@]/.test(p.host)||!p.user){$('host').focus();return}
  if($('auth').value==='key'&&!p.key){$('choose').click();return}
  if($('remember').checked) {
    const old=profiles[editing]
    p.profileId=old?.profileId||randomId()
    if(!p.key&&$('rememberPassword').checked){
      if(sameAccount(old,p)&&old.passwordId){
        p.passwordId=old.passwordId
        p.passwordSaved=!!old.passwordSaved
      }else p.passwordId=randomId()
      if(!p.passwordSaved&&!$('password').value){$('password').focus();return}
    }
    if(old?.passwordId&&old.passwordId!==p.passwordId){
      if(!await clearPassword(old)||!$('connection').open)return
    }
    const updated=profiles.slice()
    updated[editing>=0?editing:updated.length]=p
    if(!save('profiles',updated)){profileError('无法保存连接信息，请检查本机存储或取消勾选保存。');return}
    profiles.splice(0,profiles.length,...updated)
    if(old&&!sameAccount(p,old))removeRecent(old.profileId)
  }
  const target={...p,password:$('password').value}
  $('password').value=''
  $('connection').close()
  start(target)
}
