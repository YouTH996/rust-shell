// Offline WebView fixture. No connections are made and no user profiles are read.
function sampleProfiles(){
  return [
    ['开发服务器','dev.example.test','dev',22],
    ['项目仓库','git.example.test','git',2222],
    ['测试环境','192.0.2.16','tester',22],
    ['构建服务','build.example.test','runner',22],
    ['备份服务器','backup.example.test','admin',2200]
  ].map(([alias,host,user,port],i)=>({
    alias,host,user,port,monitor:true,key:i===1?'fixture.key':'',
    ...(i%2===0?{passwordId:randomId(),passwordSaved:true}:{})
  }))
}
function showQuickPreview(){
  profiles.splice(0,profiles.length,...sampleProfiles())
  ensureProfileIds()
  setRecents(profiles.slice(0,3).map(p=>p.profileId))
  showQuick()
}
;(async()=>{
  const check=(ok,msg)=>{if(!ok)throw Error(msg)}
  const wait=()=>new Promise(resolve=>setTimeout(resolve,60))
  const original=profiles.slice(),originalIds=recentIds.slice(),realStart=start
  let sent
  start=target=>{sent=target}
  try{
    profiles.splice(0,profiles.length,...sampleProfiles())
    ensureProfileIds()
    setRecents([])
    const [dev,key,stage]=profiles
    quickToggle.click()
    check(!quick.hidden&&all('.quickEntry').length===5&&document.activeElement===quickFilter,'open legacy profiles')
    quickToggle.click()
    check(quick.hidden,'toggle')
    const notifySession=(target,kind)=>{
      sessions.set(991,{id:991,target,state:'waiting',busy:true,title:'test',term:{writeln:()=>{}}})
      receive({id:991,kind,value:null})
      sessions.delete(991)
      renderTabs()
    }
    notifySession(stage,'closed')
    notifySession({...dev,profileId:undefined},'ready')
    check(!recentIds.length,'failed and temporary sessions')
    for(const item of [dev,key,dev])notifySession(item,'ready')
    check(recentIds.length===2&&recentIds[0]===dev.profileId&&recentIds[1]===key.profileId,'recent order')
    check(JSON.stringify(read('recentConnectionIds',[]))===JSON.stringify([dev.profileId,key.profileId]),'persist only ids')
    quickToggle.click()
    const box=quick.getBoundingClientRect()
    check(box.right<=innerWidth&&box.bottom<=innerHeight,'popup bounds')
    quickFilter.value='DEV.EXAMPLE'
    quickFilter.dispatchEvent(new Event('input'))
    check(all('.quickEntry').length===1,'search')
    quickFilter.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}))
    check(sent?.profileId===dev.profileId&&sent.password===''&&quick.hidden,'direct reconnect')
    quickToggle.click()
    all('.quickEntry')[1].click()
    check($('connection').open&&$('key').value==='fixture.key'&&$('password').value==='','key confirmation')
    $('connection').close()
    await wait()
    showQuick()
    all('.quickEntry')[3].click()
    check($('connection').open&&$('host').value==='build.example.test','password prompt')
    $('connection').close()
    await wait()
    showQuick()
    quick.querySelector('[aria-label="从最近使用中移除"]').click()
    check(recentIds.length===1&&profiles.length===5,'forget one recent')
    quick.querySelector('.quickGroup button').click()
    $('ok').click()
    await wait()
    check(!recentIds.length&&profiles.length===5&&dev.passwordSaved,'clear preserves profiles')
    quickFilter.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))
    check(quick.hidden,'escape')
    sent='no session'
    document.dispatchEvent(new KeyboardEvent('keydown',{code:'KeyT',ctrlKey:true,shiftKey:true,bubbles:true}))
    check(sent===undefined,'local terminal shortcut')
  }finally{
    start=realStart
    hideQuick()
    sessions.delete(991)
    profiles.splice(0,profiles.length,...original)
    save('profiles',profiles)
    setRecents(originalIds)
  }
  window.ipc.postMessage('quick-ui-ok')
})().catch(error=>window.ipc.postMessage('menu-failed:'+error.message+' '+error.stack))
