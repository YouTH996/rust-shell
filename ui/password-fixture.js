// Test-only browser fixture. The backend records the IPC messages, with no SSH connection.
;(async()=>{
  const check=(ok,msg)=>{if(!ok)throw Error(msg)}
  const wait=()=>new Promise(resolve=>setTimeout(resolve,65))
  const test={host:'example.test',port:22,user:'dev',alias:'开发服务器',monitor:true,key:''}
  const original=profiles.slice()
  const realStart=start
  let sent
  start=target=>{sent=target}
  try{
    profiles.length=0
    openConnection(test)
    const box=$('rememberPassword')
    check(!box.checked&&!box.disabled&&!$('password').value,'password default')
    box.click()
    check($('password').required,'empty password opt-in')
    $('remember').click()
    check(!box.checked&&box.disabled,'one-time login')
    $('remember').click()
    $('auth').value='key'
    $('auth').onchange()
    check($('passwordOption').hidden&&!$('password').required,'private key isolation')
    $('auth').value='password'
    $('auth').onchange()
    $('password').value='synthetic-fixture'
    box.click()
    $('sshForm').requestSubmit()
    await wait()
    check(sent.passwordId?.length===32&&!$('password').value,'missing save intent')
    check(!localStorage.getItem('profiles').includes('synthetic-fixture'),'password in profile')
    check(!profiles[0].passwordSaved,'saved before auth')
    passwordResult({target:sent},'passwordSaved',true)
    openConnection()
    document.querySelector('[data-load="0"]').click()
    check(box.checked&&!$('password').value&&!$('password').required,'saved password selection')
    check(!$('forgetPassword').hidden&&$('password').placeholder.includes('留空'),'saved password hint')
    box.click()
    check($('password').required&&profiles[0].passwordSaved,'opt out requires a fresh password')
    box.click()
    const id=sent.passwordId
    $('sshForm').requestSubmit()
    await wait()
    check(sent.password===''&&sent.passwordId===id,'reuse')
    openConnection(sent)
    $('host').value='other.test'
    $('host').dispatchEvent(new Event('input'))
    check(!box.checked&&$('forgetPassword').hidden,'changed endpoint')
    loadProfile(profiles[0],0)
    $('forgetPassword').click()
    $('ok').click()
    await wait()
    check(!box.checked&&!profiles[0].passwordId&&profiles.length===1,'forget')
    $('password').value='once-only'
    $('sshForm').requestSubmit()
    await wait()
    check(!sent.passwordId&&!localStorage.getItem('profiles').includes('once-only'),'opt out')
    $('toast').hidden=true
  }finally{
    start=realStart
    profiles.splice(0,profiles.length,...original)
    save('profiles',profiles)
  }
  window.ipc.postMessage('password-ui-ok')
})().catch(error=>window.ipc.postMessage('menu-failed:'+error.message+' '+error.stack))
