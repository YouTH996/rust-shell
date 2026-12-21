// Display fixtures for cargo test render_workbench. Never included in release assets.
receive({id:1,kind:'ready',value:'PowerShell'})
receive({id:1,kind:'data',value:btoa('Windows PowerShell\r\n\r\nPS C:\\Users\\dev> ')})
for(let i=0;i<30;i++)receive({id:0,kind:'stats',value:{
  host:'WORKSTATION',os:'Windows 11 Pro',uptime:394000,cpu:18.7,memory:[8589934592,17179869184],swap:[37072000,2147483648],
  down:Math.abs(Math.sin(i*.52)*64830+Math.cos(i)*11700),up:Math.abs(Math.sin(i*2)*16710),
  disks:[['C:\\',74500000000,250000000000],['D:\\',140000000000,512000000000]],
  processes:[['explorer.exe',2.8,147030000],['RustShell.exe',1.5,18400000],['powershell.exe',1.2,85000000],['System',0.3,900000],['svchost.exe',0.2,4980000]]
}})
receive({id:1,kind:'listing',value:{path:'C:\\Users\\dev',entries:['Desktop','Documents','Downloads','Music','Pictures','Projects','Videos','config.json','README.md'].map((name,i)=>({name,dir:i<7,size:1280,modified:1760123256,mode:'常规'}))}})
receive({id:1,kind:'fileIdle',value:true})
receive({id:1,kind:'data',value:btoa('\x1b[6n')})
if(document.querySelectorAll('#entries .fileRow').length===9 && document.querySelectorAll('#resources .meter').length===3) {
  window.ipc.postMessage('rendered')
}
