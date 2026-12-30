--!strict
-- The Luau tree owns the workspace. Documents never cross this boundary.
-- Keep this contract aligned with src/editor/workspace.rs. File contents,
-- raw paths and authorization handles never enter the UI model.
type Tab = {id: number, name: string, ext: string, dirty: boolean, selected: boolean, path: boolean}
type FileInfo = {id: number, name: string, ext: string, kind: string, size: string, star: boolean, available: boolean}
type Selection = {caption: string, color: string, english: string}
type Footer = {compatibility: string?, state: string, info: string, zoom: number, fit: boolean, areas: {Selection}, metrics: {{string}}}
type Update = {
  state: string, title: string, notes: string, package: string, hint: string,
  automatic: boolean, save_failed: boolean, blocked: boolean, percent: number,
}
type Dialog = {
  update: Update?, save_as: string?, kind: "new" | "help" | "close" | "updates",
  name: string, version: string, media: boolean, page_swipes: ("both" | "horizontal" | "off")?,
}
type Model = {
  version: string, update_badge: string, recoverable: number, mac: boolean, caption_width: number,
  width: number, height: number, tabs: {Tab}, ext: string,
  undo: boolean, redo: boolean, finding: boolean, mcp: string, section: number,
  filter: string, files: {FileInfo}, modal: boolean, status: Footer?, dialog: Dialog?, immersive: boolean,
}
local ui = require("./native-ui")
type Node = ui.Node
type Style = ui.Style
type Popup = {which: string, id: number, x: number, y: number}
type Argument = number | string | nil
local shortcut: (string) -> string = ...
local ink, sub, hint, line = "#172d32", "#607378", "#88999d", "#e4ebeb"
local green, mint, hover, white = "#087963", "#e5f5ee", "#f1f5f5", "#ffffff"
local formats: {{string}} = {
  {"docx","文字文档","#3675d2","#edf4ff","#dfedff"},
  {"xlsx","电子表格","#118062","#e6f6ed","#d7efe3"},
  {"pptx","演示文稿","#d76b34","#fff1e5","#ffe7d4"},
  {"pdf","PDF 文档","#d34e57","#feedef","#ffe1e4"},
  {"md","Markdown","#695ab6","#f1eefd","#e9e3fd"},
  {"csv","CSV 表格","#227e96","#e5f5f8","#d8eef3"}
}
local types: {[string]: {string}} = {}
for _, f in ipairs(formats) do types[f[1]]=f end
local function text(s: string, sz: number, c: string?, w: number?, extra: Style?): Node
  local style: Style = extra or {}
  style.font_size, style.color, style.font_weight = sz,c or ink,w or 400
  return ui.Text{text=s,style=style}
end
local function icon(name: string, sz: number, color: string?): Node
  if name=="logo" then
    local layers: Node = {style={width=sz,height=sz}}
    for i,c in ipairs({"#143d38","#087a68","#4cb399"}) do
      layers[i]=ui.Image{icon="logo-"..i,style={position="absolute",width=sz,height=sz,color=c}}
    end
    return ui.Div(layers)
  end
  return ui.Image{icon=name,style={width=sz,height=sz,color=color or sub}}
end
local function doc(ext: string, size: number): Node return icon("file-"..ext,size,types[ext][3]) end
local function spacer(drag: boolean?): Node return ui.Div{style={grow=true,drag=drag}} end
local function rule(): Node return ui.Div{style={height=1,background=line}} end
local function vertical(): Node return ui.Div{style={width=1,height=18,background=line}} end
local function row(style: Style, kids: Node): Node
  style.align_items="center"
  kids.style=style
  return ui.Row(kids)
end
local function col(style: Style, kids: Node): Node
  kids.style=style
  return ui.Column(kids)
end
local request: {string}? = nil
local function issue(command: string, arg: Argument)
  request={command,tostring(arg or "")}
end
local function button(id: string, cmd: string, arg: Argument, style: Style, kids: Node, tip: string?): Node
  style.align_items="center"
  style.flex_direction=style.flex_direction or "row"
  style.hover_background = style.hover_background or hover
  style.border_radius = style.border_radius or 6
  kids.id,kids.style,kids.tip=id,style,tip
  kids.onClick=function() if not style.disabled then issue(cmd,arg) end end
  return ui.Button(kids)
end
local function tool(id: string, cmd: string, name: string, tip: string, disabled: boolean?, selected: boolean?): Node
  return button(id,cmd,nil,{width=33,height=32,disabled=disabled,
    justify_content="center",background=selected and mint or nil},
    {icon(name,18,disabled and "#bdc9cc" or (selected and green or "#394c50"))},shortcut(tip))
end

local popup = ui.state(nil :: Popup?)
local chrome = ui.state(nil :: Model?)
local tab_lead = ui.state(0)
local body = ui.state(nil :: Model?)
local tools = ui.state(nil :: Model?)
local footer = ui.state(nil :: Model?)
local function agent(state: string, compact: boolean, icon_only: boolean?): Node
  if state=="hidden" then return ui.Div{} end
  local active=state~="off"
  local labels: {[string]: string} = {trusted="完全控制",granted="已授权",on="MCP 已开启",off="MCP"}
  local label = labels[state]
  local c=state=="trusted" and "#b4581c" or (active and green or sub)
  if icon_only then
    return button("mcp","mcp",nil,{width=32,height=31,justify_content="center",
      background=active and (state=="trusted" and "#fff1e2" or mint) or nil},
      {icon("plug",16,c)},label.." · MCP 连接与权限")
  end
  return button("mcp","mcp",nil,{height=31,padding_x=10,gap=6,
    background=active and (state=="trusted" and "#fff1e2" or mint) or (not compact and "#f3f6f6" or nil)},
    {icon("plug",15,c), text(label,12.5,c,500)},"MCP 连接与权限")
end

local function update_notice(m: Model, small: boolean?): Node
  if small then
    return button("updates","updates",nil,{width=32,height=29,justify_content="center",background=mint},
      {icon("refresh",15,green)},m.update_badge.." · 查看更新和下载选项")
  end
  return button("updates","updates",nil,{padding_x=9,height=29,gap=5,background=mint,hover_background="#d8f0e5"},
    {icon("refresh",14,green),text(m.update_badge,12.5,green,600,{width=111})},"查看更新和下载选项")
end

-- Draw the actual system buttons in GPUI, above menus and modal overlays.
-- Leave a fixed slot so tab titles and toolbar actions never run underneath.
local function caption_slot(m: Model): Node
  return ui.Div{id="caption.reserve", style={width=m.caption_width,height=20},vertical()}
end

local function window_home(m: Model): Node
  local small=m.width<820
  local tiny=m.width<670
  local strip: Node = {
    row({gap=7,height=33,drag=true},{icon("logo",24,green),text("轻办",17,ink,700)}),
    if m.update_badge=="" then button("updates","updates",nil,{height=28,padding_x=6,gap=6},
      if small then {text("v"..m.version,12.5,sub,500)} else
        {text("v"..m.version,12.5,sub,500),text("·",12,hint),text("检查更新",12.5,sub)},"检查更新和设置")
      else text("v"..m.version,12.5,sub,500),
    spacer(true),
  }
  if m.update_badge~="" then table.insert(strip,update_notice(m,small)) end
  table.insert(strip,agent(m.mcp,true,small))
  table.insert(strip,tool("help","help","keyboard","快捷键与触控板"))
  table.insert(strip,tool("settings","settings","settings","设置  ⌘,"))
  table.insert(strip,button("open","open",nil,{height=30,padding_x=tiny and 8 or 12,gap=7,
    background=green,hover_background="#056452"},
    if tiny then {icon("folder",17,white)} else {icon("folder",16,white),text("打开文件",13,white,600)},
    shortcut("打开文件  ⌘O")))
  table.insert(strip,caption_slot(m))
  return row({height=43,padding_x=12,gap=7,background="#edf2f2"},strip)
end

local function tab_layout(m: Model)
  local count=#m.tabs
  local selected=1
  for i,v in ipairs(m.tabs) do if v.selected then selected=i end end
  local notifying=m.ext~="" and m.update_badge~=""
  local compact=m.caption_width>0 and m.width<1000
  local narrow=m.caption_width>0 and m.width<820
  local room=m.width-m.caption_width-(m.mac and 386 or 310)
    -(notifying and (compact and 36 or 156) or 0)-(m.ext~="" and (compact and 72 or 122) or 0)
  if narrow then room+=(m.ext~="" and 95 or 37) end
  local slots=math.max(1,math.floor(room/143))
  local lead=tab_lead:get()
  if lead==0 then lead=selected-math.floor((slots-1)/2) end
  local first=math.clamp(lead,1,math.max(1,count-slots+1))
  return first,slots,room,notifying,compact,narrow
end

local function header(m: Model)
  if m.immersive then return ui.Div{} end
  if #m.tabs==0 then return if m.caption_width>0 then window_home(m) else ui.Div{} end
  local first,slots,room,notifying,compact,narrow=tab_layout(m)
  local strip: Node = {button("home","home",nil,{padding_x=narrow and 9 or 12,gap=7,height=34,
    background=m.ext=="" and white or nil},if narrow then {icon("home",17,green)} else
      {icon("home",17,green),text("首页",13,green,600)},shortcut("首页  ⌘0"))}
  local count=#m.tabs
  if m.mac then table.insert(strip,1,ui.Div{style={width=76,height=33,drag=true}}) end
  local last=math.min(count,first+slots-1)
  local w=math.clamp(math.floor((room-(count>slots and 54 or 0))/(last-first+1))-3,72,207)
  if first>1 then
    table.insert(strip,button("prev","switch",m.tabs[first-1].id,{width=22,height=28,justify_content="center"},
      {icon("left",15)},"上一个标签"))
  end
  for i=first,last do
    local t=m.tabs[i]
    local tab=button("tab."..t.id,"switch",t.id,{height=34,width=w,gap=7,padding_x=8,
      background=t.selected and white or nil,hover_background=t.selected and white or "#e6edec"},
      {doc(t.ext,17),text(t.name,12.5,t.selected and ink or sub,t.selected and 600 or 400,{width=w-66}),
       button("close."..t.id,"close",t.id,{width=19,height=20,justify_content="center",hover_background="#e2ebe9"},
         {icon(t.dirty and "dot" or "close",13,t.dirty and green or sub)},t.dirty and "未保存 · 关闭标签" or "关闭标签")},
      t.name)
    tab.menu="tab"
    tab.key=t.id
    table.insert(strip,tab)
  end
  if last<count then
    table.insert(strip,button("next","switch",m.tabs[last+1].id,{width=22,height=28,justify_content="center"},
      {icon("right",15)},"下一个标签"))
  end
  table.insert(strip,spacer(true))
  if notifying then table.insert(strip,update_notice(m,compact)) end
  if m.ext~="" then
    table.insert(strip,if compact then tool("palette","palette","search","搜索功能  ⇧⌘P")
      else button("palette","palette",nil,{width=83,height=30,gap=5,justify_content="center"},
        {icon("search",15,sub),text("找功能",12.5,sub,500)},shortcut("搜索功能  ⇧⌘P")))
    table.insert(strip,agent(m.mcp,true,narrow))
    table.insert(strip,tool("settings","settings","settings","设置  ⌘,"))
  end
  table.insert(strip,tool("menu","menu","plus","新建文件  ⌘N"))
  table.insert(strip,tool("open.tab","open","folder","打开文件  ⌘O"))
  if m.caption_width>0 then table.insert(strip,caption_slot(m)) end
  return row({height=43,background="#edf2f2",padding_x=8,gap=3},strip)
end

local function actions(m: Model)
  if m.ext=="" or m.immersive then return ui.Div{} end
  local save_tip = if m.status and m.status.compatibility then (if m.ext=="pdf" then "保存 PDF 副本  ⌘S" else "另存为 "..m.ext:upper().."  ⌘S") else "保存  ⌘S"
  local left: Node = {tool("save","save","save",save_tip),tool("save_as","save_as","save-as","另存为  ⇧⌘S")}
  if m.ext~="pdf" then table.insert(left,tool("export","export","export","导出 PDF  ⌘E")) end
  table.insert(left,vertical())
  table.insert(left,tool("undo","undo","undo","撤销  ⌘Z",not m.undo))
  table.insert(left,tool("redo","redo","redo","重做  ⇧⌘Z",not m.redo))
  return row({height=49,padding_x=11}, {
    row({gap=3},left), vertical(), spacer(),
    tool("print","print","print","打印预览  ⌘P"),
    tool("find","find","search","查找  ⌘F",false,m.finding)
  })
end

-- Keep the original value in the tooltip and on the clipboard.
local function metric_text(key: string, raw: string): string
  local n=tonumber(raw)
  if not n then return raw end
  local shown=raw
  if key=="average" and math.abs(n)<1e11 then
    local short=string.format(if math.abs(n)<1 then "%.4g" else "%.2f",n)
    if tonumber(short)~=n then shown=short end
  end
  if #shown>15 then shown=string.format("%.9g",n) end
  local prefix=if tonumber(shown)~=n then "≈" else ""
  local sign,whole,tail=shown:match("^(%-?)(%d+)(.*)$")
  if sign and whole and tail and #whole>=4 then
    local grouped=whole:reverse():gsub("(%d%d%d)","%1,"):reverse():gsub("^,","")
    shown=sign..grouped..tail
  end
  return prefix..shown
end

local function status(m: Model)
  local s=m.status
  if not s then return ui.Div{} end
  local fit=m.ext=="pdf" or m.ext=="docx" or m.ext=="pptx"
  local function scale(arg: string, name: string, tip: string, active: boolean?): Node
    return button("zoom."..arg,"zoom",arg,{width=29,height=26,justify_content="center",
      background=active and mint or nil},{icon(name,17,active and green or sub)},shortcut(tip))
  end
  local zoom: Node = {
    scale("out","minus","缩小  ⌘−"),
    button("zoom.reset","zoom","reset",{width=54,height=26,justify_content="center"},
      {text(s.zoom.."%",12.5,ink,500)},"重置为 100%"),
    scale("in","plus","放大  ⌘+")
  }
  if fit then table.insert(zoom,scale("fit","fit",if m.ext=="pdf" then "适应整页" else "适应窗口",s.fit)) end
  local available=m.width-(fit and 203 or 172)
  local elements: Node = {}
  if s.compatibility then
    local label=if m.ext=="pdf" then "另存 PDF 副本" else m.ext:sub(1,-2):upper().." · 兼容模式"
    table.insert(elements,button("compat.save","save_as",nil,
      {width=113,height=24,justify_content="center",hover_background=mint},
      {text(label,12.5,green,500)},s.compatibility))
    table.insert(elements,ui.Div{style={width=10}})
    available=math.max(0,available-123)
  end
  local items: Node = {}
  local tip: string? = nil
  local metrics: Node = {}
  for _,metric in ipairs(s.metrics) do
    local key,name,value=metric[1],metric[2],metric[3]
    local control=key=="measure" or key=="cancel" or key=="retry"
    local shown=if control then "" else metric_text(key,value)
    local width=if control then 117 else math.min(208,56+(utf8.len(shown) or #shown)*8)
    if available-width < (if #s.areas>0 then 286 else 204) then break end
    local detail=if key=="measure" then "在后台统计可见数值，重叠部分只算一次"
      elseif key=="cancel" then "停止统计"
      elseif key=="retry" then value.."\n点击重新统计可见数值"
      else "点击复制"..name.."  "..value.."\n只统计可见数值，重叠部分只算一次"
    local label=if control then name else name.."  "..shown
    table.insert(metrics,button("metric."..key,"metric",key,
      {width=width,height=24,hover_background=mint,justify_content="center"},
      {text(label,12.5,if key=="retry" then "#a54126" elseif key=="sum" or control then green else sub,500)},detail))
    available=available-width
  end
  if #s.areas==0 then
    local prefix=if s.compatibility then "" else m.ext:upper().."    ·    "
    local description=prefix..s.state.."      "..s.info
    table.insert(items,button("recovery.status","recovery",nil,{width=available,height=24,padding_x=0,hover_background=hover},
      {text(description,12.5,sub,400,{width=available})},"备份与恢复"))
    if (utf8.len(description) or #description)*13>available then tip=description end
  else
    local lines={}
    for _,a in ipairs(s.areas) do
      table.insert(lines,a.caption.."    "..a.english.."  "..a.color)
    end
    if s.info~="" then table.insert(lines,s.info) end
    table.insert(lines,shortcut("按住 ⌘ 点击可取消单个选区，Esc 退出多选"))
    tip=table.concat(lines,"\n")
    table.insert(items,text(s.state.."   ·   "..#s.areas.." 个选区",12.5,sub,400,{width=138}))
    local room=available-154
    for i,a in ipairs(s.areas) do
      local width=0
      for _,c in utf8.codes(a.caption) do width=width+(c>127 and 13 or 8) end
      if width+30+(i<#s.areas and 32 or 0)>room then
        table.insert(items,text("+"..(#s.areas-i+1),12.5,sub))
        break
      end
      table.insert(items,row({gap=6,width=width+27},{
        ui.Div{style={width=10,height=10,border_radius=2,background=a.color}},
        text(a.caption,12.5,ink,400,{width=width+3})
      }))
      room=room-width-27
    end
  end
  local details=row({width=available,height=30},items)
  details.id,details.tip="status.details",tip
  table.insert(elements,details)
  for _,metric in ipairs(metrics) do table.insert(elements,metric) end
  table.insert(elements,spacer())
  table.insert(elements,row({gap=3},zoom))
  return row({height=32,padding_x=16,background=white},elements)
end

local function library(m: Model)
  if m.ext~="" or m.immersive then return ui.Div{} end
  local integrated=m.caption_width>0 and #m.tabs==0
  local w,h=m.width,m.height-((#m.tabs>0 or integrated) and 43 or 0)
  local dense=h<680
  local short=h<420
  local narrow=w<730
  local margin=math.max(math.floor((w-1164)/2),narrow and 14 or w<940 and 25 or math.floor(w*0.047))
  local width=w-2*margin
  local gap=w<1000 and 9 or 13
  local tile=math.floor((width-5*gap)/6)
  local tiles: Node = {}
  for i,f in ipairs(formats) do
    local ext,name,c,bg,over=table.unpack(f)
    local contents: Node = {}
    local direction: "column" | "row" = if tile<110 then "column" else "row"
    if tile<110 then
      contents[1],contents[2]=doc(ext,21),text(if tile<75 then ext:upper() else name,12,ink,600)
    elseif tile>=163 and not short then
      contents[1],contents[2]=doc(ext,34),col({gap=3,width=78},{text(name,14,ink,600),text(ext:upper(),11.5,c,500)})
    else
      contents[1],contents[2]=doc(ext,26),text(name,13,ink,600)
    end
    table.insert(tiles,button("new."..ext,"new",ext,{width=tile,height=short and 52 or dense and 68 or 85,
        flex_direction=direction,gap=tile<110 and 3 or tile<141 and 6 or 12,
        background=bg,hover_background=over,justify_content="center",border_radius=10},contents,"新建"..name))
  end
  local filters: Node = {}
  for i,v in ipairs({{"clock","最近使用"},{"star","星标文件"},{"book","示例文件"}}) do
    local active=m.section==i-1
    table.insert(filters,button("section."..(i-1),"section",i-1,
       {height=32,padding_x=w<950 and 9 or 13,gap=6,background=active and mint or nil,
        hover_background=active and "#dcf2e9" or hover},
       if narrow then {text(v[2],13,active and green or sub,active and 600 or 400)}
       else {icon(v[1],16,active and green or sub),text(v[2],13.5,active and green or sub,active and 600 or 400)}))
  end
  table.insert(filters,spacer())
  if m.section==0 and m.filter=="" and #m.files>0 then
    table.insert(filters,button("clear","clear",nil,{height=28,padding_x=8},{text("清空记录",12,sub)},"只清空最近使用记录"))
  end
  table.insert(filters,row({width=math.min(268,math.floor(width*0.30)),height=33,gap=8,padding_x=10,
    border_width=1,border_color=line,border_radius=7,background="#fbfcfc"},
    {icon("search",16,hint),ui.Input{id="search",value=m.filter,style={grow=true,height=22},onChange=function(v)issue("search",v)end},
     m.filter~="" and button("reset","search","",{width=18,height=18,justify_content="center"},{icon("close",13)}) or ui.Div{}}))
  local list: Node = {}
  local typew=math.floor(width*.17)
  local sizew=math.floor(width*.14)
  local rowh=short and 39 or dense and 46 or math.max(52,math.min(63,math.floor((h-406)/6)))
  local function column(s: string, w: number, c: string?, sz: number?): Node return text(s,sz or 13,c or sub,400,{width=w}) end
  for _,v in ipairs(m.files) do
    local example=m.section==2
    local cmds: Node = if example then
      {text("打开副本",12.5,green,500),icon("right",14,green)}
    else
      {button("star."..v.id,"star",v.id,{height=29,width=29,justify_content="center"},
        {icon(v.star and "star-on" or "star",16,v.star and "#d99836" or hint)},v.star and "取消星标" or "添加星标"),
        button("forget."..v.id,"forget",v.id,{height=29,width=29,justify_content="center"},
        {icon("close",15,hint)},m.section==0 and "从最近使用移除" or "取消星标")}
    local file=button("file."..v.id,example and "example" or "file",example and v.ext or v.id,
       {height=rowh,padding_x=13,border_radius=6,hover_background="#f4f8f7"},
       {row({gap=12,grow=true},{doc(v.ext,24),text(v.name,14,v.available and ink or hint,500,{width=width-typew-sizew-164})}),
        column(v.kind,typew),column(v.size,sizew,v.available and sub or "#bb5b50"),
        row({width=88,gap=6,justify_content="end"},cmds)},v.name)
    file.key=v.id
    file.menu="file"
    table.insert(list,file)
    table.insert(list,rule())
  end
  if #list==0 then
    local empty=m.filter~="" and "没有匹配的文件" or (m.section==1 and "在最近使用中点击星标即可收藏文件" or "打开或保存的文件会显示在这里")
    table.insert(list,row({height=120,gap=9,justify_content="center"},{icon(m.filter~="" and "search" or "folder",21,hint),text(empty,14,sub)}))
  end
  local heading=if integrated then ui.Div{} else row({height=short and 44 or dense and 58 or 77,gap=narrow and 5 or 11},{
    m.mac and #m.tabs==0 and ui.Div{style={width=math.max(0,81-margin),height=44,drag=true}} or ui.Div{},
    icon("logo",34,green),text("轻办",23,ink,700),
    if m.update_badge=="" then button("updates","updates",nil,{height=29,padding_x=6,gap=7},
      {text("v"..m.version,12.5,sub,500),text("·",12,hint),text("检查更新",12.5,sub)},"检查更新和设置")
      else text("v"..m.version,12.5,sub,500),
    spacer(true),
    if m.update_badge~="" then update_notice(m,narrow) else ui.Div{},
    agent(m.mcp,false,narrow),
    tool("help","help","keyboard","快捷键与触控板"),
    tool("settings","settings","settings","设置  ⌘,"),
    button("open","open",nil,{height=36,padding_x=16,gap=8,border_radius=7,background=green,hover_background="#056452"},
        {icon("folder",17,white),text("打开文件",14,white,600)},shortcut("打开文件  ⌘O"))})
  return col({grow=true,padding_x=margin,background=white},{
    heading,rule(),
    row({height=short and 37 or dense and 46 or 64,gap=8},{text("新建文件",16,ink,600),spacer(),
       button("recovery","recovery",nil,{height=29,gap=6,padding_x=7,background=if m.recoverable>0 then mint else nil},
         {icon("clock",15,if m.recoverable>0 then green else sub),
          text(if m.recoverable>0 then "待恢复  "..m.recoverable else "备份与恢复",12.5,if m.recoverable>0 then green else sub,500)}),
       button("images","images",nil,{height=29,gap=6,padding_x=7},{icon("image",15,sub),text("图片转 PDF",12.5,sub,500)})}),
    row({gap=gap},tiles),
    ui.Div{style={height=short and 7 or dense and 16 or 35}},
    row({gap=5,height=37},filters),
    ui.Div{style={height=short and 5 or dense and 9 or 15}},
    row({height=short and 26 or 33,background="#f5f8f8",border_radius=5,padding_x=13},
      {text("文件名",12,sub,500,{grow=true}),column("类型",typew,sub,12),column("大小",sizew,sub,12),ui.Div{style={width=88}}}),
    col({grow=true,scroll=true,scroll_id="library."..m.section},list),
    if short then ui.Div{} else row({height=dense and 32 or 43,justify_content="center",gap=6},
      {icon("drop",15,hint),text(shortcut("拖入文件，或按 ⌘ O 打开本地文件"),12,hint)})
  })
end

local function menu()
  local p=popup:get()
  if not p then return ui.Div{} end
  local m=assert(body:get())
  local items: Node = {}
  local function add(label: string, cmd: string, arg: string | number, glyph: string)
    table.insert(items,button("context."..cmd,cmd,arg,{height=32,padding_x=9,gap=9},
      {icon(glyph,15),text(label,13)}))
  end
  if p.which=="tab" then
    for i,t in ipairs(m.tabs) do
      if t.id==p.id then
        if not t.selected then add("切换到此标签","switch",t.id,"tabs") end
        add("保存","save",t.id,"save")
        add("另存为…","save_as",t.id,"save-as")
        if t.path then add("复制文件路径","copy_tab",t.id,"copy") end
        if i>1 then add("将标签移到最前","tab_first",t.id,"left") end
        if i<#m.tabs then add("将标签移到最后","tab_last",t.id,"right") end
        add("关闭标签","close",t.id,"close")
      end
    end
  elseif p.which=="file" then
    for _,v in ipairs(m.files) do
      if v.id==p.id then
        if m.section==2 then add("打开副本","example",v.ext,"folder")
        else
          add("打开文件","file",v.id,"folder")
          add("复制文件路径","copy_file",v.id,"copy")
          add(v.star and "取消星标" or "添加星标","star",v.id,"star")
          if m.section==0 then add("从最近使用移除","forget",v.id,"close") end
        end
      end
    end
  end
  return button("dismiss","",nil,{position="absolute",left=0,top=0,width=m.width,height=m.height,hover_background="#00000000"},{
      col({position="absolute",top=math.max(5,math.min(p.y,m.height-32*#items-19)),left=math.min(p.x,m.width-189),
         background=white,width=181,border_radius=9,border_width=1,border_color=line,shadow=true,padding=5},items)})
end
local function update_panel(u: Update, version: string, add: (Node)->())
  local state=u.state
  local error_state=state=="failed" or state=="offline"
  local offer=state=="available"
  local function space(n: number) add(ui.Div{style={height=n}}) end
  local function action(cmd: string,label: string,primary: boolean?,disabled: boolean?): Node
    local bg=disabled and "#e8eeee" or (primary and green or "#f2f6f5")
    return button("dialog."..cmd,cmd,nil,{height=33,padding_x=14,background=bg,
      disabled=disabled,hover_background=primary and "#056452" or "#e6efec"},
      {text(label,13,disabled and hint or (primary and white or ink),500)})
  end
  add(row({gap=12,height=51},{
    icon("logo",39,green),
    col({grow=true,gap=3},{
      text(u.title,16,error_state and "#b2493a" or ink,600,{width=395}),
      text("当前版本 v"..version.."   ·   fuyaten.online",12.5,sub)
    })
  }))
  if u.notes~="" then
    space(14)
    add(col({height=119,scroll=true,scroll_id="update.notes",padding=11,background="#f5f8f7",border_radius=7},
      {text(u.notes,13,"#405458",400,{width=431,wrap=true})}))
  end
  if u.package~="" and not error_state then
    space(7)
    add(row({height=28},{text(u.package,13,green,500)}))
  end
  if state=="downloading" or state=="ready" then
    space(7)
    add(ui.Div{style={height=4,background=line,border_radius=2},
      ui.Div{style={height=4,width=math.floor(466*u.percent/100),background=green,border_radius=2}}})
  end
  if u.hint~="" then
    space(11)
    add(text(u.hint,12.5,(u.blocked or error_state) and "#a04c31" or sub,400,{width=464,wrap=true}))
  end
  if state=="installing" then return end
  space(16)
  add(rule())
  space(10)
  local check: Node={style={width=15,height=15,border_radius=4,border_width=1,
    background=u.automatic and green or white,border_color=u.automatic and green or "#9caeae"}}
  if u.automatic then table.insert(check,icon("check",13,white)) end
  add(row({height=30},{
    button("dialog.update_auto","update_auto",nil,{height=30,padding_x=3,gap=8},
      {ui.Div(check),text("启动时检查更新",13,ink)},"仅查询公开版本信息，不发送文档或文件名"),
    spacer()
  }))
  if u.save_failed then add(text("未能保存设置，请检查本地目录权限。",12,"#b2493a")) end
  space(13)
  local controls: Node={}
  if offer then
    table.insert(controls,button("dialog.update_skip","update_skip",nil,{height=33,padding_x=4},
      {text("跳过此版本",12.5,sub)}))
  elseif state=="downloading" then
    table.insert(controls,action("update_stop","取消下载"))
  end
  table.insert(controls,spacer())
  if offer or state=="ready" then
    table.insert(controls,action("update_later",if state=="ready" then "稍后安装" else "稍后提醒"))
  end
  if state=="available" then
    table.insert(controls,action("update_download",if u.blocked then "仅下载" else "下载并重启安装",true))
  elseif state=="ready" then
    table.insert(controls,action("update_install","重启安装",true,u.blocked))
  elseif error_state then
    table.insert(controls,action("update_check","重新检查",state=="offline"))
    if state=="failed" then table.insert(controls,action("update_site","前往个人站",true)) end
  elseif state=="current" then
    table.insert(controls,action("update_check","重新检查",true))
  else
    table.insert(controls,action("dialog_cancel",if state=="downloading" then "后台下载" else "关闭"))
  end
  add(row({height=33,gap=9},controls))
end

-- Keep transient workspace state separate from permissions and document data.
local help_section=ui.state("general")
local function swipe_options(current: string): Node
  local function option(mode: string, title: string, width: number, tip: string): Node
    local selected=mode==current
    return button("dialog.swipes."..mode,"page_swipes",mode,
      {width=width,height=24,border_radius=5,justify_content="center",
        background=if selected then green else nil,hover_background=if selected then green else line},
      {text(title,12.5,if selected then white else sub,if selected then 600 else 500)},tip)
  end
  return row({height=30,gap=8},{
    text("边缘滑动翻页",13,ink),text("单页预览和演示",12,sub),spacer(),
    row({height=28,padding=2,gap=2,border_radius=7,background=hover},{
      option("both","横纵滑动",82,"滑到页面边缘后，继续横滑或竖滑可翻页"),
      option("horizontal","仅横滑",72,"仅在页面左右边缘继续横滑时翻页"),
      option("off","关闭",58,"关闭触控板翻页，仍可平移页面和使用鼠标滚轮")
    })
  })
end
local function shortcuts(m: Model, add: (Node) -> ())
  local selected=help_section:get()
  local tabs: Node = {}
  for _,tab in ipairs({
    {"general","常用"}, {"touch","触控板"}, {"sheet","表格"},
    {"word","文档"}, {"slides","演示"}, {"pdf","PDF"},
  }) do
    local key=tab[1]
    local active=key==selected
    table.insert(tabs,ui.Button{id="dialog.keys."..key,
      style={width=if key=="touch" then 85 else 74,height=30,border_radius=6,
        align_items="center",justify_content="center",background=if active then mint else nil,
        hover_background=if active then mint else hover},
      onClick=function() help_section:set(key) end,
      text(tab[2],13,if active then green else sub,if active then 650 else 500)})
  end
  add(row({gap=5,height=32},tabs))
  add(ui.Div{style={height=9}})
  local groups: {[string]: {{string}}} = {
    general={
      {"切换设置 / 搜索功能","⌘ ,   /   ⇧ ⌘ P"},
      {"新建 / 打开","⌘ N   /   ⌘ O"},
      {"保存 / 另存为","⌘ S   /   ⇧ ⌘ S"},
      {"导出 PDF / 打印预览","⌘ E   /   ⌘ P"},
      {"撤销 / 重做","⌘ Z   /   ⇧ ⌘ Z"},
      {"切换查找 / 匹配下一项","⌘ F   /   Enter"},
      {"放大 / 缩小","⌘ +   /   ⌘ −"},
      {"首页 / 切换标签","⌘ 0   /   ⌘ 1 – 9"},
      {"关闭标签 / 退出","⌘ W   /   ⌘ Q"},
      {"加粗 / 斜体 / 下划线","⌘ B   /   ⌘ I   /   ⌘ U"},
      {"Markdown 查看与即时编辑","⇧ ⌘ V"},
    },
    touch={
      {"平移表格或页面","双指上下、左右滑动"},
      {"以指针位置缩放",if m.mac then "双指捏合或 ⌘ 滚动" else "Ctrl 滚动"},
      if m.mac then {"智能缩放 / 恢复原比例","双指轻点两下"} else {"恢复 100%","点按右下角缩放比例"},
      {"打开右键菜单",if m.mac then "双指点按或 Control 点按" else "双指点按"},
      {"选词 / 选段（PDF 选行）","双击 / 连点三次，按住可拖选"},
      {"浏览更多工具或标签","在工具栏或标签栏双指横滑"},
      {"选择整行或整列","沿行号或列标按住拖动"},
      {"延伸表格选区","按住拖到视口边缘"},
      {"统一调整行高或列宽","选中行列，拖动表头分隔线"},
      {"横向滚动","⇧ 滚动"},
    },
    sheet={
      {"定位单元格或多个区域","⌘ G   ·   A2:A9,C2:C9"},
      {"跳到数据边缘","⌘ 方向键"},
      {"追加 / 扩展 / 取消多选","⌘ 点按   /   ⇧ 点按   /   Esc"},
      {"移动 / 复制单元格","拖动选区边框   /   ⌘ 拖动边框"},
      {"插入函数 / 切换绝对引用","⇧ F3   /   F4"},
      {"仅粘贴值 / 选择性粘贴","⇧ ⌘ V   /   ⌥ ⌘ V"},
      {"向下 / 向右填充","⌘ D   /   ⌘ R"},
      {"填到相邻数据末尾","双击选区右下角"},
      {"批量插入或删除行列","选中行号或列标后右键"},
      {"切换工作表","⌘ Page Up   /   ⌘ Page Down"},
    },
    word={
      {"选取连续文字","按住拖动，可跨页"},
      {"复制单元格为表格文本","跨单元格拖动后 ⌘ C"},
      {"粘贴为纯文本","⇧ ⌘ V"},
      {"加粗 / 斜体 / 下划线","⌘ B   /   ⌘ I   /   ⌘ U"},
      {"插入超链接","⌘ K"},
      {"查看批注和修订","工具栏 → 审阅"},
      {"调整列表层级","Tab   /   ⇧ Tab"},
      {"合并或拆分单元格","工具栏 → 表格"},
      {"段落间距与分页","工具栏 → 段落"},
      {"拖动调整段落缩进","页面 → 显示标尺"},
    },
    slides={
      {"复制所选页 / 设置超链接","⌘ D   /   ⌘ K"},
      {"粘贴为纯文本","⇧ ⌘ V"},
      {"全屏放映 / 窗口放映","F5   /   ⇧ F5"},
      {"上一步 / 下一步 / 跳过本页","←   /   →   /   Page Down"},
      {"总览 / 跳到指定页","G   /   页码 + Enter"},
      {"画笔 / 清除本页笔迹","I   /   E"},
      {"讲者窗口 / 隐藏讲者内容","P   /   H"},
      {"控制条 / 播放或暂停 / 静音","C   /   K   /   M"},
      {"黑屏或恢复 / 退出放映","B   /   Esc"},
      {"复制对象 / 限定移动方向","⌘ 拖动   /   ⇧ 拖动"},
    },
    pdf={
      {"查找文字 / 跳转页码","⌘ F   /   ⌘ G"},
      {"选择本页文字 / 复制","⌘ A   /   ⌘ C"},
      {"为所选文字添加书签","⌘ D"},
      {"高亮 / 下划线","⇧ ⌘ H   /   ⌘ U"},
      {"多选 / 连续选页","⌘ 点按缩略图   /   ⇧ 点按缩略图"},
      {"适应宽度或整页","页面菜单或正文右键"},
      {"调整页序","在阅读模式拖动缩略图"},
      {"修改原文或换图","编辑 PDF → 选择"},
      {"应用当前编辑 / 取消","⌘ Enter   /   Esc"},
      {"另存副本","⇧ ⌘ S"},
    }
  }
  local keys=groups[selected] or groups.general
  local reserved=if selected=="touch" then 30 else 0
  local h=math.clamp(math.floor((m.height-255-reserved)/#keys),19,30)
  for _,pair in ipairs(keys) do
    add(row({height=h},{text(pair[1],13,ink),spacer(),text(shortcut(pair[2]),13,sub,500)}))
  end
  if selected=="touch" then add(swipe_options(assert(m.dialog).page_swipes or "both")) end
end

local function dialog()
  local m=assert(body:get())
  local info=m.dialog
  if not info then return ui.Div{} end
  local title=({new="新建文件",help="快捷键与触控板",close="保存更改？",updates="软件更新"})[info.kind]
  local width=info.kind=="help" and 530 or (info.kind=="updates" and 512 or (info.kind=="close" and 448 or 458))
  local contents: Node = {row({height=32,gap=10},{
    text(title,19,ink,650), spacer(),
    if info.update and info.update.state=="installing" then ui.Div{} else tool("dialog.cancel","dialog_cancel","close","取消  Esc")
  }),ui.Div{style={height=13}}}
  local function add(node: Node) table.insert(contents,node) end
  if info.kind=="updates" then
    update_panel(assert(info.update),info.version,add)
  elseif info.kind=="new" then
    for _,f in ipairs(formats) do
      local ext=f[1]
      add(button("dialog.new."..ext,"dialog_new",ext,{height=46,padding_x=10,gap=13,hover_background=f[4]},
        {doc(ext,26),text(f[2],14,ink,500),spacer(),text(ext:upper(),12,sub),icon("right",14,hint)}))
    end
    add(ui.Div{style={height=8}})
    add(rule())
    add(ui.Div{style={height=8}})
    add(button("dialog.images","dialog_images",nil,{height=41,padding_x=13,gap=16},
      {icon("image",20,green),text("图片转 PDF",14,green,500),spacer(),icon("right",14,hint)}))
  elseif info.kind=="help" then
    shortcuts(m,add)
    add(ui.Div{style={height=11}})
    add(rule())
    add(ui.Div{style={height=11}})
    add(row({height=22},{text("轻办  v"..info.version.."     ·     本地离线编辑",13,green,600),spacer(),
      button("dialog.updates","updates",nil,{height=24,padding_x=6,gap=5},
      {icon("refresh",14,green),text("检查更新",12.5,green,500)})}))
    add(ui.Div{style={height=6}})
    add(text("Office 使用简化排版，复杂样式、图表和动画可能无法完整预览。",12,sub))
    add(text("重要文件建议另存副本。PDF 可编辑原文、批注和整理页面。",12,sub))
    if info.media then add(text("媒体播放使用 FFmpeg（LGPLv2.1+），许可随应用提供，源码见对应版本的发布页。",12,sub)) end
  else
    add(text(info.name,15,ink,600,{width=width-48}))
    add(ui.Div{style={height=6}})
    local note=if info.save_as=="pdf" then "组页可能改变书签和附件。将另存为 PDF 副本，保留原文件。"
      elseif info.save_as then "修改将另存为 "..info.save_as:upper().."，原文件保持不变。"
      else "此文件有未保存的修改。放弃更改后将无法恢复。"
    add(text(note,13,sub))
    add(ui.Div{style={height=26}})
    add(row({gap=9,height=34},{
      button("dialog.discard","dialog_discard",nil,{height=34,padding_x=10,hover_background="#fff0ef"},
        {text("放弃更改",13,"#bf433d",500)}),spacer(),
      button("dialog.back","dialog_cancel",nil,{height=34,padding_x=17,background="#f5f7f7",hover_background="#e8efed"},
        {text("取消",13,ink,500)}),
      button("dialog.save","dialog_save",nil,{height=34,padding_x=22,background=green,hover_background="#056452"},
        {text(if info.save_as then "另存为…" else "保存",13,white,600)})
    }))
  end
  -- Keep the title and close control outside the scrolling body when
  -- a Windows user shortens the window while a dialog is open.
  if m.caption_width>0 and m.height<555 and info.kind~="close" then
    local body_items: Node = {}
    for i=3,#contents do table.insert(body_items,contents[i]) end
    local limit=math.max(80,m.height-2*23-32-13-24)
    local compact: Node = {contents[1],contents[2],
      col({max_height=limit,scroll=true,scroll_id="dialog."..info.kind},body_items)}
    contents=compact
  end
  local card=button("dialog.card","",nil,{flex_direction="column",width=width,padding=23,
     border_radius=13,shadow=true,background=white,hover_background=white},contents)
  assert(card.style).align_items="stretch"
  return button("dialog.overlay","dialog_cancel",nil,{position="absolute",width=m.width,height=m.height,
    justify_content="center",background="#132a354f",hover_background="#132a354f",border_radius=0},{card})
end

local function part(name: string, render: () -> Node): Node return ui.component{key=name,cache=true,render=render} end
local runtime=ui.app{title="轻办",root=col({grow=true},{
    part("documents",function() return header(assert(chrome:get())) end),
    part("commands",function() return actions(assert(tools:get())) end),
    part("library",function() return library(assert(body:get())) end),
    part("status",function() return status(assert(footer:get())) end),
    part("context",menu),
    part("dialog",dialog)
})}
local app = {
  begin=runtime.begin, snapshot=runtime.snapshot, advance=runtime.advance,
  finish=runtime.finish, rollback=runtime.rollback, dispose=runtime.dispose,
}
function app.present(m: Model, update_tabs: boolean, update_tools: boolean, update_status: boolean, update_body: boolean)
  if update_tabs then
    local old=chrome:get()
    if not old or old.width~=m.width or #old.tabs~=#m.tabs then
      tab_lead:set(0)
    else
      for i,v in ipairs(m.tabs) do
        if old.tabs[i].selected~=v.selected or old.tabs[i].id~=v.id then
          tab_lead:set(0)
          break
        end
      end
    end
    chrome:set(m)
  end
  if update_tools then tools:set(m) end
  if update_status then footer:set(m) end
  if update_body then
    if not m.dialog or m.dialog.kind~="help" then help_section:set("general") end
    body:set(m)
  end
  if m.modal or m.immersive then popup:set(nil) end
end
function app.pan_tabs(step: number)
  local m=chrome:get()
  if not m or popup:get() or m.immersive or m.modal then return end
  local first,slots=tab_layout(m)
  if #m.tabs>slots then tab_lead:set(math.clamp(first+step,1,#m.tabs-slots+1)) end
end
function app.context(which: string, id: number, x: number, y: number)
  popup:set({which=which,id=id,x=x,y=y})
end
function app.click(id: string, value: string)
  request=nil
  runtime.dispatch(id,value)
  popup:set(nil)
  if request then return request[1],request[2] end
  return nil, nil
end
function app.dismiss() popup:set(nil) end
return app
