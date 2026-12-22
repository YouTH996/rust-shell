// Test only. The WebView has an IPC recorder and no active SSH backend.
;(async() => {
  const s=active
  const original={target:s.target,path:s.path,entries:s.entries,action:s.action,transfers:s.transfers,lastUpload:s.lastUpload}
  s.transfers=[]
  const drop=(token,node)=>{
    const box=node.getBoundingClientRect()
    const point=[box.left+box.width/2,box.top+box.height/2].map(x=>Math.round(x*devicePixelRatio))
    window.fileDrag({phase:'enter',point,count:2})
    window.fileDrag({phase:'over',point})
    if(token===3&&!node.closest('.dropTarget'))throw Error('missing folder highlight')
    if(token===6&&(!$('terminals').classList.contains('dropTarget')||!$('dropHint').textContent.includes('/home/test')))throw Error('missing terminal target')
    window.fileDrag({phase:'drop',point,count:2,token})
    if(document.querySelector('.dropTarget')||!$('dropHint').hidden)throw Error('stale highlight')
    s.busy=false
  }
  drop(1,$('entries').firstElementChild)
  s.target={host:'example.test',user:'test'}
  s.path='/home/test'
  s.entries=[{name:'文档',dir:true,mode:'0755'}]
  renderFiles()
  drop(2,document.querySelector('#files .table'))
  drop(3,$('entries').querySelector('.fileRow>span'))
  drop(4,document.querySelector('#tree [data-destination="/home/test/文档"]'))
  drop(5,$('crumbs').children[2])
  drop(6,$('console'))
  s.busy=true
  drop(7,$('entries').firstElementChild)
  fileControls()
  if($('uploadFolder').hidden || $('uploadFolder').disabled)throw Error('missing directory picker')
  $('uploadFolder').click()
  const sample={local:'C:\\demo\\<项目>.zip',path:'/home/test/<项目>.zip',localSize:2048,remoteSize:980,localTime:1785300000,remoteTime:1785100000}
  const closeChoice=async(id)=>{
    const closed=new Promise(resolve=>conflictDialog.addEventListener('close',resolve,{once:true}))
    $(id).click()
    await closed
  }
  handleFile(s,'uploadStart',{name:'<项目>.zip',dir:s.path,uploaded:0})
  handleFile(s,'uploadConflict',{...sample,token:101})
  if(!conflictDialog.open||$('conflictRemote').textContent!==sample.path||$('conflictAll').checked||document.activeElement!==$('skipUpload'))throw Error('bad conflict details or default choice')
  $('conflictAll').click()
  await closeChoice('replaceUpload')
  handleFile(s,'complete',{name:'<项目>.zip',total:2048,overwritten:true})
  if(s.transfers.at(-1).status!=='已覆盖')throw Error('overwrite history')
  handleFile(s,'uploadConflict',{...sample,token:102})
  if($('conflictAll').checked)throw Error('stale batch confirmation')
  await closeChoice('skipUpload')
  handleFile(s,'uploadConflict',{...sample,token:103})
  await closeChoice('cancelUpload')
  handleFile(s,'uploadStart',{name:'文件夹',dir:s.path,uploaded:0})
  handleFile(s,'uploadFolder',{created:true})
  handleFile(s,'uploadStart',{name:'保护.txt',dir:s.path+'/文件夹',uploaded:0})
  handleFile(s,'uploadSkipped',{reason:'远端已有同名项，保留原内容'})
  handleFile(s,'uploadSummary',{dir:s.path,summary:{uploaded:0,created:1,merged:0,skipped:1,failed:0}})
  handleFile(s,'fileIdle',true)
  document.querySelector('[data-pane="transfers"]').click()
  const records=$('transfers').textContent
  if(!['已创建','新建 1 个目录','跳过 1 项','保护.txt','远端已有同名项'].every(x=>records.includes(x)))throw Error('incomplete directory history')
  document.querySelector('[data-pane="files"]').click()
  window.ipc.postMessage('folder-ui-ok')
  const show=node=>node.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:innerWidth-1,clientY:innerHeight-1}))
  const option=(label,panel=menuRoot)=>{
    const item=[...panel.querySelectorAll('button')].find(b=>b.textContent===label)
    if(!item)throw Error('missing '+label)
    return item
  }
  const settle=()=>new Promise(resolve=>setTimeout(resolve,45))
  show($('entries').firstElementChild)
  const bounds=menuRoot.getBoundingClientRect()
  if(bounds.bottom>innerHeight||bounds.right>innerWidth||s.selected.name!=='文档')throw Error('menu position/target')
  for(const title of ['刷新','打开','打开方式','选择文本编辑器','复制路径','下载','上传…','打包传输','新建','重命名','删除','快速删除 (rm命令)','文件权限…'])option(title)
  if(!option('打开方式').disabled||option('下载').disabled)throw Error('directory actions')
  option('上传…').click()
  option('上传文件夹…',menuChild).click()
  handleFile(s,'fileIdle',true)
  show(document.querySelector('#tree [data-destination="/home/test/文档"]'))
  option('文件权限…').click()
  $('fileMode').value='4755'
  $('fileMode').oninput()
  document.querySelector('.modeGrid [data-bit="1"]').click()
  if($('fileMode').value!=='4754')throw Error('octal mode')
  $('ok').click()
  await settle()
  handleFile(s,'fileIdle',true)
  show($('entries').firstElementChild)
  option('快速删除 (rm命令)').click()
  if(!$('ok').disabled||!$('body').textContent.includes('/home/test/文档'))throw Error('delete confirmation')
  $('cancel').click()
  await settle()
  if(s.busy||$('ok').disabled)throw Error('cancel delete')
  show($('entries'))
  if(!option('删除').disabled||s.selected)throw Error('stale selection')
  option('新建').click()
  option('文件',menuChild)
  option('文件夹',menuChild)
  dismissMenu()
  s.entries.push({name:'notes.txt',dir:false,mode:'0644'})
  renderFiles()
  show($('entries').lastElementChild)
  option('打开方式').click()
  option('内置文本编辑器',menuChild).click()
  handleFile(s,'editText',{path:'/home/test/notes.txt',text:'<b>示例</b>'})
  handleFile(s,'fileIdle',true)
  if($('editBuffer').value!=='<b>示例</b>')throw Error('editor contents')
  $('cancel').click()
  await settle()
  handleFile(s,'fileIdle',true)
  Object.assign(s,original)
  $('toast').hidden=true
  renderFiles()
  show($('entries').firstElementChild)
  if(!option('快速删除 (rm命令)').disabled)throw Error('local rm')
  dismissMenu()
  s.selected=null
  renderFiles()
  window.ipc.postMessage('menu-ok')
})().catch(error=>window.ipc.postMessage('menu-failed:'+error.message+' '+error.stack))
