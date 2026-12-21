--!strict
local make_graph = require("./runtime/reactivity")
local make_snapshot = require("./runtime/snapshot")
local make_router = require("./runtime/router")

export type Style = make_snapshot.Style
export type Node = make_snapshot.Node
export type Component = make_snapshot.Component
export type State<T> = make_graph.State<T>
export type Computed<T> = make_graph.Computed<T>
export type Route = make_router.Route
export type Page = make_router.Page
type Handler = make_snapshot.Handler
type Index = make_snapshot.Index
type Cleanup = () -> ()
type Mounted = {component: Component, cleanup: Cleanup?}
type Handlers = {[string]: Handler}
type Components = {[string]: Component}
type Mounts = {[string]: Mounted}
type Transaction = {
    working: Mounts, order: {string}, writes: {[State<any>]: {unknown}},
    created: {[string]: boolean}, ids: Handlers, components: Components, previous_order: {string},
}
type Options = {
    title: string?, width: number?, height: number?, root: Node?,
    routes: {Route}?, initial: string?, params: make_router.Params?, data: {}?,
}
local validate: ({}) -> () = ...
-- Heterogeneous states share one rollback log. The public get/set pair
-- always uses the specific value type chosen when a state is created.
local named_states: {[string]: State<any>} = {}
local transaction: Transaction?
local revision = 0

local function record_write(state: State<any>, old: unknown)
    revision += 1
    if transaction and not transaction.writes[state] then transaction.writes[state] = {old} end
end
local graph, detach_constant = make_graph(record_write)
local resolve, cacheable, leaf_changes = make_snapshot(graph.computed, detach_constant)

local function control(kind: string)
    return function(props: Node?): Node
        local node: Node = props or {}
        node.kind = kind
        return node
    end
end

local ui = {
    batch = graph.batch, computed = graph.computed, memo = graph.computed,
    invalidate = graph.invalidate, dispose = graph.dispose,
    Div = control("Div"), Text = control("Text"), Image = control("Image"),
    Button = control("Button"), Input = control("Input"), Slider = control("Slider"),
    Canvas = control("Canvas"), Group = control("Group"), Circle = control("Circle"),
    Rect = control("Rect"), Path = control("Path"), Toggle = control("Toggle"), Table = control("Table"),
}
function ui.state<T>(value: T, key: string?): State<T>
    local state = graph.state(value)
    if key ~= nil then
        assert(type(key)=='string' and key~='', 'state key must be a non-empty string')
        assert(not named_states[key], 'duplicate state key: '..key)
        named_states[key] = state
        if transaction then transaction.created[key]=true end
    end
    return state
end
function ui.binding<T>(fn: () -> T)
    assert(type(fn)=='function', 'binding expects function')
    return {__binding=fn}
end

local function container(props: Node?, direction: "row" | "column"): Node
    local node: Node = props or {}
    local style: Style = node.style or {}
    if node.gap ~= nil then style.gap = node.gap end
    style.flex_direction = direction
    node.style = style
    return ui.Div(node)
end
function ui.Column(props: Node?): Node return container(props, 'column') end
function ui.Row(props: Node?): Node return container(props, 'row') end
function ui.page(page: Page): Page
    assert(type(page.setup)=='function', 'page.setup required')
    return page
end
function ui.route(route: Route): Route return route end
function ui.component(spec: Component | (() -> Node)): Node
    if type(spec)=='function' then return spec() end
    assert(type(spec)=='table' and type(spec.key)=='string' and spec.key~='', 'component requires a stable key')
    assert(type(spec.render)=='function', 'component requires render')
    for _,name in ipairs{'onMount','onUnmount'} do
        assert(spec[name]==nil or type(spec[name])=='function', spec.key..'.'..name..' expects function')
    end
    return {__component=spec}
end

local function dispatch(node: Handler, value: any)
    if node.kind == 'Toggle' then
        value = not assert(node.model):get()
    elseif node.kind == 'Table' then
        if node.onRowClick then node.onRowClick(value) end
        return
    end
    if node.model then node.model:set(value) end
    if node.onChange then node.onChange(value) end
    if node.onClick then node.onClick() end
end

function ui.app(spec: Options)
    assert((spec.root ~= nil) ~= (spec.routes ~= nil), 'provide either root or routes')
    local ids: Handlers, pending_ids: Handlers = {}, {}
    local active: Mounts, pending_components: Components = {}, {}
    local active_order: {string}, pending_order: {string} = {}, {}
    local function stage(index: Index, scope: number?)
        pending_ids = index.ids
        pending_components, pending_order = index.components, index.order
        if scope then
            pending_components, pending_order = {}, {}
            for i,key in ipairs(index.order) do
                local identity = tostring(scope)..'/'..key
                pending_components[identity] = index.components[key]
                pending_order[i] = identity
            end
        end
        if not transaction then ids = pending_ids end
    end
    -- A text edit or a reorder usually retains every mounted component.
    -- Copy the committed set only before the first mount or unmount.
    local function edit_mounts(t: Transaction)
        if t.working ~= active then return end
        t.working, t.order = {}, {}
        for i,key in ipairs(active_order) do
            t.working[key], t.order[i] = active[key], key
        end
    end
    local router: make_router.Router?
    local prepared: make_snapshot.Props?, prepared_at: number?
    if spec.routes then
        local options: make_router.Options = {
            routes=spec.routes, initial=assert(spec.initial, "initial route required"),
            params=spec.params, data=spec.data,
        }
        router = make_router(graph.state, options, function(page: make_router.Current)
            -- A direct Luau navigation has no Rust transaction around it.
            if not transaction then
                local candidate = resolve(page.root)
                validate(assert(candidate.root))
                return function()
                    stage(candidate, page.scope)
                    prepared, prepared_at = candidate.root, revision
                end
            end
            return nil
        end)
    end
    local function snapshot(): (make_snapshot.Props, string?, string?, number?)
        local page = router and router:current()
        -- Direct navigation already resolved and indexed this tree. Reuse it
        -- once unless another write intervened before the first snapshot.
        local ready = prepared
        prepared = nil
        if ready and page and prepared_at==revision then return ready, page.name, page.title, page.scope end
        local index = resolve(if page then page.root else assert(spec.root))
        stage(index, page and page.scope)
        return assert(index.root), page and page.name, page and page.title, page and page.scope
    end
    local published: make_snapshot.Props?, published_scope: number?
    local function update()
        local root, name, title, scope = snapshot()
        local patches: {make_snapshot.Props}, full: make_snapshot.Props? = {}, nil
        if published_scope ~= scope or not leaf_changes(published, root, patches) then
            full, patches = root, {}
        end
        published, published_scope = root, scope
        return full, patches, name, title
    end
    local function call_hook(component: Component, name: "onMount" | "onUnmount", errors: {string}): Cleanup?
        local fn = if name == "onMount" then component.onMount else component.onUnmount
        if fn then
            local ok, result=pcall(fn)
            if not ok then errors[#errors+1]=name..' ['..component.key..']: '..tostring(result); return nil end
            return result
        end
        return nil
    end
    local function mount(component: Component, errors: {string}): Mounted
        local cleanup=call_hook(component, 'onMount', errors)
        if cleanup~=nil and type(cleanup)~='function' then
            errors[#errors+1]='onMount ['..component.key..']: expected cleanup function or nil'
            cleanup=nil
        end
        return {component=component,cleanup=cleanup}
    end
    local function unmount(entry: Mounted, errors: {string})
        if entry.cleanup then
            local ok, err=pcall(entry.cleanup)
            if not ok then errors[#errors+1]='cleanup ['..entry.component.key..']: '..tostring(err) end
        end
        call_hook(entry.component, 'onUnmount', errors)
    end
    return {
        title=spec.title or (router and assert(router:current()).title) or 'Luau UI',
        width=spec.width or 660, height=spec.height or 900,
        snapshot=snapshot, update=update, router=router, is_snapshot_cacheable=cacheable,
        export_state=function()
            local result: {[string]: string | boolean | number}={}
            for key,state in pairs(named_states) do
                local value=state:get()
                if type(value)=='boolean' or type(value)=='number' or type(value)=='string' then result[key]=value end
            end
            return result
        end,
        import_state=function(values: {[string]: unknown}, force: boolean?)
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
            local t,errors=assert(transaction),{}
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
            active,active_order,ids=assert(transaction).working,pending_order,pending_ids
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
        dispatch=function(id: string, value: any)
            prepared = nil
            local node=assert(ids[id], 'unknown event id: '..tostring(id))
            return ui.batch(dispatch, node, value)
        end
    }
end
return ui
