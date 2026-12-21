-- This describes the native controls exposed to a typed workspace.
export type Style = {
    width: number?, height: number?, grow: boolean?, padding: number?, padding_x: number?, gap: number?,
    background: string?, hover_background: string?, border_radius: number?, border_width: number?,
    border_color: string?, font_size: number?, font_weight: number?, color: string?,
    align_items: ("center" | "stretch")?, justify_content: ("center" | "end" | "space-between")?,
    flex_direction: ("row" | "column")?, drag: boolean?, scroll: boolean?, scroll_id: string?,
    shadow: boolean?, position: "absolute"?, left: number?, top: number?, disabled: boolean?,
}
export type Node = {
    [number]: Node,
    kind: string?, id: string?, text: string?, icon: string?, menu: string?, key: number?,
    tip: string?, value: string?, style: Style?, gap: number?,
    onClick: (() -> ())?, onChange: ((string) -> ())?,
    __component: Component?,
}
export type Component = {
    key: string, render: () -> Node, cache: boolean?,
    onMount: (() -> (() -> ())?)?, onUnmount: (() -> ())?,
}
export type State<T> = {get: (State<T>) -> T, set: (State<T>, T) -> ()}

local validate: ({})->() = ...
-- Both public entry points use this application, graph and transaction boundary.
local ui = {}
local named_states, transaction = {}, nil
local revision = 0

local function record_write(state, old)
    revision = revision + 1
    if transaction and not transaction.writes[state] then transaction.writes[state] = {old} end
end
local _, detach_constant = require('./ui/reactivity')(ui, record_write)
local make_state = ui.state
function ui.state<T>(value: T, key: string?): State<T>
    local state = make_state(value)
    if key ~= nil then
        assert(type(key)=='string' and key~='', 'state key must be a non-empty string')
        assert(not named_states[key], 'duplicate state key: '..key)
        named_states[key] = state
        if transaction then transaction.created[key]=true end
    end
    return state
end
ui.memo = ui.computed
function ui.binding(fn)
    assert(type(fn)=='function', 'binding expects function')
    return {__binding=fn}
end

for _,kind in ipairs{'Div','Text','Image','Button','Input','Slider','Canvas','Group','Circle','Rect','Path','Toggle','Table'} do
    ui[kind] = function(props: Node?): Node
        local node: Node = props or {}
        node.kind = kind
        return node
    end
end
local function container(props: Node, direction: "row" | "column"): Node
    props = props or {}
    props.style = props.style or {}
    if props.gap ~= nil then props.style.gap = props.gap end
    props.style.flex_direction = direction
    return ui.Div(props)
end
function ui.Column(props: Node): Node return container(props, 'column') end
function ui.Row(props: Node): Node return container(props, 'row') end
function ui.page(page) assert(type(page.setup)=='function', 'page.setup required'); return page end
function ui.route(route) return route end
function ui.component(spec: Component | (() -> Node)): Node
    if type(spec)=='function' then return spec() end
    assert(type(spec)=='table' and type(spec.key)=='string' and spec.key~='', 'component requires a stable key')
    assert(type(spec.render)=='function', 'component requires render')
    for _,name in ipairs{'onMount','onUnmount'} do
        assert(spec[name]==nil or type(spec[name])=='function', spec.key..'.'..name..' expects function')
    end
    return {__component=spec}
end

local resolve, cacheable, leaf_changes = require('./ui/snapshot')(ui, detach_constant)
local make_router = require('./ui/router')

local function dispatch(node, value)
    if node.kind == 'Toggle' then
        value = not node.model:get()
    elseif node.kind == 'Table' then
        if node.onRowClick then node.onRowClick(value) end
        return
    end
    if node.model then node.model:set(value) end
    if node.onChange then node.onChange(value) end
    if node.onClick then node.onClick() end
end

function ui.app(spec)
    assert((spec.root ~= nil) ~= (spec.routes ~= nil), 'provide either root or routes')
    local ids, pending_ids = {}, {}
    local active, pending_components, active_order, pending_order = {}, {}, {}, {}
    local function stage(index, scope)
        pending_ids = index.ids
        pending_components, pending_order = index.components, index.order
        if scope then
            pending_components, pending_order = {}, {}
            for i,key in ipairs(index.order) do
                local identity = scope..'/'..key
                pending_components[identity] = index.components[key]
                pending_order[i] = identity
            end
        end
        if not transaction then ids = pending_ids end
    end
    -- A text edit or a reorder usually retains every mounted component.
    -- Copy the committed set only before the first mount or unmount.
    local function edit_mounts(t)
        if t.working ~= active then return end
        t.working, t.order = {}, {}
        for i,key in ipairs(active_order) do
            t.working[key], t.order[i] = active[key], key
        end
    end
    local router, prepared, prepared_at
    if spec.routes then
        router = make_router(ui, spec, function(page)
            -- A direct Luau navigation has no Rust transaction around it.
            if not transaction then
                local candidate = resolve(page.root)
                validate(candidate.root)
                return function()
                    stage(candidate, page.scope)
                    prepared, prepared_at = candidate.root, revision
                end
            end
            return nil
        end)
    end
    local function snapshot()
        local page = router and router:current()
        -- Direct navigation already resolved and indexed this tree. Reuse it
        -- once unless another write intervened before the first snapshot.
        local ready = prepared
        prepared = nil
        if ready and prepared_at==revision then return ready, page.name, page.title, page.scope end
        local index = resolve(page and page.root or spec.root)
        stage(index, page and page.scope)
        return index.root, page and page.name, page and page.title, page and page.scope
    end
    local published, published_scope
    local function update()
        local root, name, title = snapshot()
        local scope = router and router:current().scope
        local patches, full = {}, nil
        if published_scope ~= scope or not leaf_changes(published, root, patches) then
            full, patches = root, {}
        end
        published, published_scope = root, scope
        return full, patches, name, title
    end
    local function call_hook(component, name, errors)
        if component[name] then
            local ok, result=pcall(component[name])
            if not ok then errors[#errors+1]=name..' ['..component.key..']: '..tostring(result); return nil end
            return result
        end
        return nil
    end
    local function mount(component, errors)
        local cleanup=call_hook(component, 'onMount', errors)
        if cleanup~=nil and type(cleanup)~='function' then
            errors[#errors+1]='onMount ['..component.key..']: expected cleanup function or nil'
            cleanup=nil
        end
        return {component=component,cleanup=cleanup}
    end
    local function unmount(entry, errors)
        if entry.cleanup then
            local ok, err=pcall(entry.cleanup)
            if not ok then errors[#errors+1]='cleanup ['..entry.component.key..']: '..tostring(err) end
        end
        call_hook(entry.component, 'onUnmount', errors)
    end
    return {
        title=spec.title or (router and router:current().title) or 'Luau UI',
        width=spec.width or 660, height=spec.height or 900,
        snapshot=snapshot, update=update, router=router, is_snapshot_cacheable=cacheable,
        export_state=function()
            local result={}
            for key,state in pairs(named_states) do
                local value=state:get()
                if type(value)=='boolean' or type(value)=='number' or type(value)=='string' then result[key]=value end
            end
            return result
        end,
        import_state=function(values, force)
            for key,value in pairs(values) do
                local state=named_states[key]
                if state and (force or type(state:get())==type(value)) then state:set(value) end
            end
        end,
        begin=function()
            assert(not transaction, 'nested UI transaction')
            transaction={working=active, order=active_order, writes={}, created={},
                ids=pending_ids, components=pending_components, previous_order=pending_order}
        end,
        -- Mount into a provisional set. Give new hooks a validated snapshot
        -- before releasing resources owned by the currently visible tree.
        advance=function()
            local t,errors=transaction,{}
            local changed=false
            for _,key in ipairs(pending_order) do
                if not t.working[key] then
                    edit_mounts(t)
                    local component=pending_components[key]
                    t.working[key]=mount(component,errors)
                    t.order[#t.order+1]=key
                    if #errors>0 then error(table.concat(errors,'\n'),0) end
                    if component.onMount then changed=true end
                end
            end
            if changed then return true end
            for i=#t.order,1,-1 do
                local key=t.order[i]
                if not pending_components[key] then
                    edit_mounts(t)
                    local entry=t.working[key]
                    t.working[key]=nil
                    table.remove(t.order,i)
                    unmount(entry,errors)
                    if #errors>0 then error(table.concat(errors,'\n'),0) end
                    if entry.cleanup or entry.component.onUnmount then changed=true end
                end
            end
            return changed
        end,
        finish=function()
            active,active_order,ids=transaction.working,pending_order,pending_ids
            transaction=nil
        end,
        rollback=function()
            local t,errors=transaction,{}
            if not t then return '' end
            for i=#t.order,1,-1 do
                local key=t.order[i]
                if t.working[key]~=active[key] then unmount(t.working[key],errors) end
            end
            -- Restore navigation and user values before reacquiring released
            -- resources. A surviving mount must observe the original page.
            local function restore()
                for state,old in pairs(t.writes) do state:set(old[1]) end
            end
            restore()
            for _,key in ipairs(active_order) do
                if t.working[key]~=active[key] then active[key]=mount(active[key].component,errors) end
            end
            pending_ids,pending_components,pending_order=t.ids,t.components,t.previous_order
            transaction=nil
            for key in pairs(t.created) do named_states[key]=nil end
            -- Compensating mounts can themselves write state. Discard those
            -- writes too, leaving their subscriptions and cleanup installed.
            restore()
            return table.concat(errors,'\n')
        end,
        dispose=function()
            local errors={}
            for i=#active_order,1,-1 do unmount(active[active_order[i]], errors) end
            active,active_order={},{}
            return table.concat(errors, '\n')
        end,
        dispatch=function(id,value)
            prepared = nil
            local node=assert(ids[id], 'unknown event id: '..tostring(id))
            return ui.batch(dispatch, node, value)
        end
    }
end
return ui
