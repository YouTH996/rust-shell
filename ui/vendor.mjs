import { createRequire } from 'node:module'
import { mkdirSync, copyFileSync, writeFileSync } from 'node:fs'
const lucide = createRequire(import.meta.url)('lucide')
const names = `Terminal SquareTerminal Folder FolderOpen FolderPlus File FileText FileCode FileJson FileImage FileArchive FileBox
Server Monitor Cpu MemoryStick HardDrive Activity ArrowUp ArrowDown ArrowLeft ArrowRight ArrowUpRight ChevronDown ChevronRight ChevronUp
PanelLeft PanelBottom Plus X Minus Search Settings Check RefreshCw Download Upload Home Copy Clipboard Trash2 Eraser
CircleHelp Clock History Command CornerDownLeft Maximize2 Minimize2 Network Gauge ShieldCheck KeyRound LockKeyhole Eye EyeOff
Pencil Zap Play ListFilter Ellipsis TriangleAlert CircleCheck CircleX Info CirclePlus Save Star Laptop Cable Unplug
Layers PanelLeftClose PanelLeftOpen FolderTree ArrowUpDown FileTerminal FileCog Braces SquareChevronRight Boxes
ArrowDownUp Globe EthernetPort House BookOpen Database FileKey Timer CalendarDays MoveUpRight EllipsisVertical HardDriveDownload`.split(/\s+/)
const out = 'ui/vendor/'
mkdirSync(out, {recursive:true})
const icons = Object.fromEntries(names.map(name => {
  const svg = lucide[name][2].map(([tag,attrs]) =>
    '<'+tag+' '+Object.entries(attrs).map(([k,v]) => k+'="'+v+'"').join(' ')+'/>').join('')
  return [name,svg]
}))
writeFileSync(out+'icons.js', 'const icons = '+JSON.stringify(icons)+';')
for (const pkg of ['xterm','addon-fit','addon-search']) {
  const dir = 'node_modules/@xterm/'+pkg+'/'
  copyFileSync(dir+'lib/'+pkg+'.js',out+pkg+'.js')
  copyFileSync(dir+'LICENSE',out+pkg+'.LICENSE')
}
copyFileSync('node_modules/@xterm/xterm/css/xterm.css',out+'xterm.css')
copyFileSync('node_modules/lucide/LICENSE',out+'lucide.LICENSE')
