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
function loadProfile(item={},index=-1) {
  editing=index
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
  $(item.host?'password':'host').focus()
}
function showProfiles(){
  $('saved').innerHTML=profiles.map((p,i)=>`<div class="profile"><button data-load="${i}" title="${esc(p.user+'@'+p.host)}">${icon('Server')}<span class="elide">${esc(p.alias||p.host)}</span></button><button title="移除配置" data-remove="${i}">${icon('X')}</button></div>`).join('')||'<div class="tiny">暂无已保存的连接</div>'
  for(const btn of all('[data-load]'))btn.onclick=()=>loadProfile(profiles[btn.dataset.load],+btn.dataset.load)
  for(const btn of all('[data-remove]'))btn.onclick=async()=>{
    if(!await modal('移除配置','<p>从本机移除此连接配置？已打开的会话不会断开。</p>','移除'))return
    profiles.splice(+btn.dataset.remove,1)
    save('profiles',profiles)
    loadProfile()
    showProfiles()
  }
}
function openConnection(p={}){
  showProfiles()
  $('connection').showModal()
  loadProfile(p,profiles.findIndex(q=>q.host===p.host&&q.port===p.port&&q.user===p.user))
}
$('connect').onclick=()=>openConnection()
$('reset').onclick=()=>loadProfile()
$('choose').onclick=()=>post(null,'chooseKey')
$('auth').onchange=()=>{
  $('keyRow').hidden=$('auth').value!=='key'
  $('passwordLabel').textContent=$('keyRow').hidden?'密码':'私钥口令（可选）'
  $('password').value=''
}
$('connection').onclose=()=>{$('password').value=''}
$('sshForm').onsubmit=e=>{
  e.preventDefault()
  const p={alias:$('alias').value.trim(),host:$('host').value.trim().replace(/^\[(.+)\]$/,'$1'),port:+$('port').value,user:$('user').value.trim(),monitor:$('capture').checked,key:$('auth').value==='key'?$('key').value:''}
  if(!p.host||/[\s/@]/.test(p.host)||!p.user){$('host').focus();return}
  if($('auth').value==='key'&&!p.key){$('choose').click();return}
  if($('remember').checked) {
    if(editing>=0) profiles[editing]=p
    else profiles.push(p)
    save('profiles',profiles)
  }
  const target={...p,password:$('password').value}
  $('password').value=''
  $('connection').close()
  start(target)
}
