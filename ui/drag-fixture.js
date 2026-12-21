// Test only. The WebView has an IPC recorder and no active SSH backend.
;(() => {
  const s=active
  const original={target:s.target,path:s.path,entries:s.entries,action:s.action,transfers:s.transfers,lastUpload:s.lastUpload}
  s.transfers=[]
  const drop=(token,node)=>{
    const box=node.getBoundingClientRect()
    const point=[box.left+box.width/2,box.top+box.height/2].map(x=>Math.round(x*devicePixelRatio))
    window.fileDrag({phase:'enter',point,count:2})
    window.fileDrag({phase:'over',point})
    if(token===3&&!node.closest('.dropTarget'))throw Error('missing folder highlight')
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
  Object.assign(s,original)
  $('toast').hidden=true
  renderFiles()
})()
