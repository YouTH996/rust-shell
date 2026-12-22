'use strict'

// Anchor the menu to the clicked entry. Never reuse a selection from another listing.
let menuRoot,menuChild,menuOwner
function hideChild(){
  menuChild?.remove()
  menuOwner?.classList.remove('expanded')
  menuOwner?.setAttribute('aria-expanded','false')
  menuOwner=menuChild=null
}
function dismissMenu(){
  hideChild()
  menuRoot?.remove()
  menuRoot=null
}
function placeMenu(menu,x,y,anchor){
  document.body.append(menu)
  const w=menu.offsetWidth,h=menu.offsetHeight
  if(anchor&&x+w>innerWidth-6)x=anchor.left-w+2
  menu.style.left=Math.max(6,Math.min(x,innerWidth-w-6))+'px'
  menu.style.top=Math.max(6,Math.min(y,innerHeight-h-6))+'px'
}
function buildMenu(items){
  const panel=document.createElement('div')
  panel.className='fileMenu'
  panel.setAttribute('role','menu')
  for(const item of items){
    if(!item){panel.append(document.createElement('hr'));continue}
    const [label,img,action,enabled=true,danger=false]=item
    const button=document.createElement('button'),submenu=Array.isArray(action)
    button.type='button'
    button.setAttribute('role','menuitem')
    button.disabled=!enabled
    if(danger)button.className='danger'
    button.innerHTML=icon(img)+'<span class="elide">'+esc(label)+'</span>'+(submenu?icon('ChevronRight','arrow'):'')
    if(submenu){
      button.setAttribute('aria-haspopup','menu')
      button.setAttribute('aria-expanded','false')
    }
    function expand(){
      if(panel!==menuRoot||button===menuOwner)return
      hideChild()
      if(!submenu||button.disabled)return
      menuOwner=button
      button.classList.add('expanded')
      button.setAttribute('aria-expanded','true')
      menuChild=buildMenu(action)
      const rect=button.getBoundingClientRect()
      placeMenu(menuChild,rect.right-2,rect.top-5,rect)
    }
    button.onpointerenter=expand
    button.onclick=()=>{
      if(submenu){expand();menuChild.querySelector('button:enabled')?.focus();return}
      dismissMenu()
      action()
    }
    panel.append(button)
  }
  panel.oncontextmenu=e=>e.preventDefault()
  panel.onscroll=()=>{if(panel===menuRoot)hideChild()}
  return panel
}
document.addEventListener('pointerdown',e=>{if(!e.target.closest('.fileMenu'))dismissMenu()},true)
window.addEventListener('blur',dismissMenu)
window.addEventListener('resize',dismissMenu)
document.addEventListener('keydown',e=>{
  if(!menuRoot)return
  const panel=e.target.closest('.fileMenu')||menuRoot
  const buttons=[...panel.querySelectorAll('button:enabled')]
  const index=buttons.indexOf(e.target)
  if(e.key==='Escape'||e.key==='Tab')dismissMenu()
  else if(e.key==='ArrowLeft'&&menuChild){menuOwner.focus();hideChild()}
  else if(e.key==='ArrowRight'&&e.target.hasAttribute('aria-haspopup'))e.target.click()
  else if(['ArrowUp','ArrowDown'].includes(e.key)){
    if(panel===menuRoot)hideChild()
    const next=index+(e.key==='ArrowDown'?1:-1)
    buttons[(next+buttons.length)%buttons.length]?.focus()
  }else return
  e.stopPropagation()
  e.preventDefault()
},true)

function editFile(s,f,editor=read('fileEditor','builtin')){
  fileRequest(s,'edit',{path:s.path,name:f.name,editor})
}
function setEditor(id,label){
  save('fileEditor',id)
  toast('默认文本编辑器 · '+label)
}
async function resumeEditor(s){
  if(!s?.editEvent||s!==active||s.busy||document.querySelector('dialog[open]'))return
  const {kind,value}=s.editEvent
  s.editEvent=null
  if(kind==='editorChosen'){
    save('customEditorName',value)
    setEditor('custom',value)
    return
  }
  if(kind==='externalEdit'){
    s.externalPath=value
    const accept=await modal('在外部编辑器中修改',`<code>${esc(value)}</code>
      <p>请在编辑器中保存并关闭临时副本，然后读取修改。确认内容后才会替换原文件，取消会丢弃临时副本。</p>
      <p class="editError">${esc(s.fileError)}</p>`,'读取修改')
    fileRequest(s,accept?'importEdit':'cancelEdit')
    return
  }
  s.editing=value
  const answer=modal('文本编辑',`<code>${esc(value.path)}</code>
    <textarea id="editBuffer" aria-label="文件内容" wrap="off" spellcheck="false"></textarea>
    <div class="tiny">UTF-8 · Ctrl+S 保存并替换原文件。替换后所有者或扩展属性可能改变。</div>
    <div class="editError">${esc(value.error)}</div>`,'保存并替换',true)
  const buffer=$('editBuffer')
  buffer.value=value.text
  buffer.onkeydown=e=>{
    if(e.ctrlKey&&e.key.toLowerCase()==='s'){e.preventDefault();$('ok').click()}
  }
  buffer.focus()
  if(await answer){
    s.editing={path:value.path,text:buffer.value}
    fileRequest(s,'saveEdit',{text:buffer.value})
  }else fileRequest(s,'cancelEdit')
}
document.addEventListener('close',()=>setTimeout(()=>resumeEditor(active),0),true)

async function promptName(s,path,f,folder=false){
  const heading=f?'重命名':folder?'新建文件夹':'新建文件'
  const answer=modal(heading,`<code>${esc(path)}</code><label>名称<input id="itemName" required maxlength="255" autocomplete="off"></label>`,f?'重命名':'创建')
  const input=$('itemName')
  if(f){
    input.value=f.name
    const dot=f.name.lastIndexOf('.')
    input.setSelectionRange(0,!f.dir&&dot>0?dot:f.name.length)
  }
  if(!await answer)return
  const name=input.value
  if(folder)fileRequest(s,'mkdir',{path,name})
  else if(!f)fileRequest(s,'manage',{path,name,change:{kind:'create'}})
  else if(name!==f.name)fileRequest(s,'manage',{path,name:f.name,change:{kind:'rename',to:name}})
}
async function confirmRemoval(s,path,f,fast){
  const confirmed=childPath(s,f.name)
  const title=fast?'快速删除（rm 命令）':'确认删除'
  const question=modal(title,`<code class="targetName">${esc(confirmed)}</code>
    <p>${fast?'将通过 SSH 执行 rm 命令，':''}永久删除${f.link?'此链接':f.dir?'此目录及其全部内容':'此文件'}。此操作无法撤销。</p>
    ${fast?'<label>输入目标名称以确认<input required id="confirmName" autocomplete="off"></label>':''}`,'永久删除')
  $('ok').classList.add('destructive')
  if(fast){
    const input=$('confirmName')
    $('ok').disabled=true
    input.oninput=()=>{$('ok').disabled=input.value!==f.name}
  }else $('cancel').focus()
  const proceed=await question
  $('ok').disabled=false
  $('ok').classList.remove('destructive')
  if(proceed&&(!fast||$('confirmName').value===f.name)){
    fileRequest(s,'manage',{path,name:f.name,change:{kind:'delete',confirmed,fast,directory:f.dir}})
  }
}
async function permissions(s,path,f){
  const target=`<code>${esc(childPath(s,f.name))}</code>`
  const apply=change=>fileRequest(s,'manage',{path,name:f.name,change})
  if(!s.target){
    if(await modal('文件权限',target+`<label class="checkbox"><input type="checkbox" id="readonly" ${f.mode==='只读'?'checked':''}>只读</label>`,'应用'))
      apply({kind:'readonly',enabled:$('readonly').checked})
    return
  }
  const roles=['所有者','用户组','其他用户'],flags=['读取','写入','执行']
  const grid=roles.map((role,i)=>'<span>'+role+'</span>'+flags.map((flag,j)=>
    `<input type="checkbox" aria-label="${role}${flag}" data-bit="${1<<(8-i*3-j)}">`).join('')).join('')
  const answer=modal('文件权限',target+`<div class="modeGrid"><span>用户</span><span>读取</span><span>写入</span><span>执行</span>${grid}</div>
    <label>八进制权限<input id="fileMode" required pattern="[0-7]{3,4}" maxlength="4" placeholder="例如 0755" autocomplete="off"></label>
    <div class="tiny">仅应用于所选项目。四位数的首位是特殊权限。</div>`,'应用')
  const mode=$('fileMode'),checks=all('.modeGrid input')
  mode.value=f.mode||''
  mode.oninput=()=>{
    for(const box of checks)box.checked=!!(parseInt(mode.value,8)&Number(box.dataset.bit))
  }
  mode.oninput()
  for(const box of checks)box.onchange=()=>{
    const extra=parseInt(mode.value,8)&0o7000
    mode.value=checks.reduce((m,c)=>m|(c.checked?Number(c.dataset.bit):0),extra).toString(8).padStart(4,'0')
  }
  if(await answer)apply({kind:'chmod',mode:parseInt(mode.value,8)})
}

$('files').addEventListener('contextmenu',e=>{
  e.preventDefault()
  dismissMenu()
  const s=active
  if(!s||!s.path||s.state!=='online'||s.busy)return toast('请等待目录加载或当前操作完成')
  const row=e.target.closest('#entries .fileRow'),tree=e.target.closest('#tree [data-destination]')
  const path=s.path,remote=!!s.target
  const f=row?.fileEntry||(tree&&s.entries.find(x=>x.dir&&childPath(s,x.name)===tree.dataset.destination))
  const shortcut=!!tree&&!f
  const full=f?childPath(s,f.name):shortcut?tree.dataset.destination:path
  const destination=shortcut||f?.dir?full:path
  const textFile=!!f&&!f.dir&&!f.link
  const regular=!!f&&!f.link
  s.selected=f||null
  for(const r of all('#entries .fileRow'))r.classList.toggle('selected',!!f&&r.fileEntry===f)
  fileControls()
  const preferred=read('fileEditor','builtin'),custom=read('customEditorName','')
  const editors=[['builtin','内置文本编辑器','FileText'],['notepad','记事本','Pencil']]
  if(custom)editors.push(['custom',custom,'FileCog'])
  const openWith=editors.map(([id,label,img])=>[label,img,()=>editFile(s,f,id)])
  openWith.push(null,['只读预览','Eye',()=>fileRequest(s,'preview',{path:full})])
  const defaults=editors.map(([id,label,img])=>[label,preferred===id?'Check':img,()=>setEditor(id,label)])
  defaults.push(null,['选择程序…','FolderOpen',()=>fileRequest(s,'pickEditor')])
  const upload=folders=>fileRequest(s,'upload',{path:destination,current:path,folders})
  menuRoot=buildMenu([
    ['刷新','RefreshCw',()=>browse(path)], null,
    ['打开','FolderOpen',()=>shortcut?browse(full):openEntry(f),!!f||shortcut],
    ['打开方式','FileCog',openWith,textFile],
    ['选择文本编辑器','Pencil',defaults], null,
    ['复制路径','Copy',()=>copyText(full),!!full], null,
    ['下载','Download',()=>fileRequest(s,'download',{path:full}),remote&&regular],
    ['上传…','Upload',[['上传文件…','File',()=>upload(false)],['上传文件夹…','Folder',()=>upload(true)]],remote], null,
    ['打包传输','FileArchive',()=>fileRequest(s,'archive',{path,name:f.name}),regular], null,
    ['新建','Plus',[['文件','File',()=>promptName(s,path,null)],['文件夹','FolderPlus',()=>promptName(s,path,null,true)]],!shortcut], null,
    ['重命名','Pencil',()=>promptName(s,path,f),!!f],
    ['删除','Trash2',()=>confirmRemoval(s,path,f,false),!!f&&(remote||!f.link),true],
    ['快速删除 (rm命令)','Zap',()=>confirmRemoval(s,path,f,true),remote&&!!f,true], null,
    ['文件权限…','LockKeyhole',()=>permissions(s,path,f),regular&&(remote||!f.dir)]
  ])
  placeMenu(menuRoot,e.clientX,e.clientY)
  menuRoot.querySelector('button')?.focus({preventScroll:true})
})
