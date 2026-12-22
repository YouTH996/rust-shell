// Optional screenshot for the offline WebView test. Uses synthetic data only.
;(()=>{
  const s=active
  s.target={host:'example.test',port:22,user:'dev',alias:'开发服务器'}
  s.title=s.target.alias
  s.path='/home/dev'
  s.stats={...localStats.stats,os:'Linux',disks:[['/',58200000000,82000000000],['/data',128000000000,200000000000]],
    processes:[['node',2.8,147030000],['nginx',1.5,18400000],['bash',1.2,8500000],['sshd',0.3,900000]]}
  s.samples=localStats.samples
  s.entries=['assets','backup','projects','scripts','web','config.json','README.md','server.log'].map((name,i)=>({
    name,dir:i<5,mode:i<5?'0755':'0644',modified:1760123256-i*3420,size:1278*i}))
  s.term.reset()
  s.term.write('\x1b[32mdev@example.test\x1b[0m:\x1b[34m~\x1b[0m$ pwd\r\n/home/dev\r\n\x1b[32mdev@example.test\x1b[0m:\x1b[34m~\x1b[0m$ ')
  refreshStatus()
  renderFiles()
  const row=$('entries').firstElementChild
  const {left,top}=row.getBoundingClientRect()
  row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:left+112,clientY:top+18}))
  const create=[...menuRoot.querySelectorAll('button')].find(b=>b.textContent==='新建')
  create.dispatchEvent(new PointerEvent('pointerenter'))
})()
