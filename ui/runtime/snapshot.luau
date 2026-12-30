--!strict
-- This describes the native controls exposed to a typed workspace.
export type Style = {
    width: number?, height: number?, max_height: number?, grow: boolean?, padding: number?, padding_x: number?, gap: number?,
    background: string?, hover_background: string?, border_radius: number?, border_width: number?,
    border_color: string?, font_size: number?, font_weight: number?, color: string?,
    align_items: ("center" | "stretch")?, justify_content: ("center" | "end" | "space-between")?,
    flex_direction: ("row" | "column")?, drag: boolean?, scroll: boolean?, wrap: boolean?, scroll_id: string?,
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
export type Handler = {
    kind: string?, model: {get: (any) -> any, set: (any, any) -> ()}?,
    onClick: (() -> ())?, onChange: ((any) -> ())?, onRowClick: ((number) -> ())?,
}
-- Descriptions are heterogeneous: children occupy integer slots, bindings
-- may resolve to scalars, and styles and controls carry different keys.
export type Props = {[string | number]: any}
type Seen = {[{}]: boolean}
export type Index = {
    ids: {[string]: Handler}, components: {[string]: Component}, order: {string}, root: Props?,
}
type Memo<T> = {get: (Memo<T>) -> T, dispose: (Memo<T>) -> ()}
type Compute = <T>(() -> T) -> Memo<T>
type Detach = <T>(Memo<T>) -> boolean

-- Resolve descriptions once per update. GPUI never calls Luau while painting.
local interactive: {[string]: boolean} = {Button=true, Input=true, Slider=true, Toggle=true, Table=true}
local private: {[string]: boolean} = {model=true, onClick=true, onChange=true, onRowClick=true}
local accepted: {[string]: {[string]: boolean}} = {
    onClick={Button=true}, onChange={Input=true, Slider=true, Toggle=true}, onRowClick={Table=true},
}

local function validate(node: Props, path: string)
    if interactive[node.kind] or node.id ~= nil or node.onClick ~= nil or node.onChange ~= nil
        or node.model ~= nil or node.onRowClick ~= nil then
        local id: unknown = node.id
        if type(id)~='string' or not id:find('%S') then
            error(path..' ('..node.kind..').id requires a stable, non-empty string')
        end
    end
    for name,kinds in pairs(accepted) do
        if node[name] ~= nil and (not kinds[node.kind] or type(node[name]) ~= 'function') then
            local property = path..' ('..node.kind..' '..node.id..').'..name
            if not kinds[node.kind] then error(property..' is not supported by this control') end
            error(property..' expects a function')
        end
    end
    if node.model ~= nil then
        assert(accepted.onChange[node.kind], path..' ('..node.kind..').model is not supported')
        assert(type(node.model)=='table' and type(node.model.get)=='function' and type(node.model.set)=='function',
            path..' ('..node.id..').model expects ui.state')
    end
    if node.kind == 'Toggle' then
        assert(node.model and type(node.model:get())=='boolean', node.id..'.model expects a boolean state')
    end
end

local function new_index(): Index
    return {ids={}, components={}, order={}}
end
local function add_component(index: Index, key: string, spec: Component)
    if index.components[key] then error('duplicate component key: '..key) end
    index.components[key] = spec
    index.order[#index.order+1] = key
end
local function add_id(index: Index, id: string, node: Handler)
    if index.ids[id] then error('duplicate id: '..id) end
    index.ids[id] = node
end

-- Do not publish an application-owned table as a handler. A later render
-- may assign its callbacks in place and then fail validation.
local empty_handler: Handler = {}
local function event_handler(node: Props): Handler
    if not interactive[node.kind] then return empty_handler end
    return {kind=node.kind, model=node.model, onClick=node.onClick,
            onChange=node.onChange, onRowClick=node.onRowClick}
end

-- The application owns the input tables. Only the resolved copies are shared.
local function same_fields(old: Props?, next_node: Props, skip_children: boolean?): boolean
    if not old then return false end
    for k,v in pairs(next_node) do
        if (not skip_children or type(k)~='number') and not rawequal(old[k], v) then return false end
    end
    for k in pairs(old) do
        if next_node[k] == nil then return false end
    end
    return true
end

-- Compatibility API for callers requesting binding patches directly.
-- Any change to structure, layout or an anonymous leaf publishes a full tree.
local function leaf_changes(old: Props?, node: Props, patches: {Props}): boolean
    if rawequal(old, node) then return true end
    if not old or old.kind~=node.kind or old.id~=node.id or #old~=#node then return false end
    if #node==0 then
        if not node.id then return false end
        patches[#patches+1] = node
        return true
    end
    if not same_fields(old, node, true) then return false end
    for i = 1, #node do
        if not leaf_changes(old[i], node[i], patches) then return false end
    end
    return true
end

return function(compute: Compute, detach_constant: Detach)
    local immutable: Seen = setmetatable({}, {__mode='k'})
    local previous: {[{}]: Props} = setmetatable({}, {__mode='k'})
    local components: {[{}]: Memo<Index> | Index} = setmetatable({}, {__mode='k'})
    local resolve: (unknown, Seen, Index, string) -> any

    local function component_tree(component: Component, description: Node, seen: Seen, index: Index): Props
        local result = resolve(description, seen, index, 'component['..component.key..']')
        assert(type(result)=='table' and result.kind, 'component render must return one UI element')
        local out: Props = table.clone(result)
        local keys = {component.key}
        local nested_keys: {string}? = result.__component_keys
        if nested_keys then table.move(nested_keys, 1, #nested_keys, 2, keys) end
        out.__component_keys = keys
        immutable[out] = true
        return out
    end
    local function cached_tree(value: Props, component: Component): Index
        local cached = components[value]
        if cached then
            if (cached :: Index).root then return cached :: Index end
            return (cached :: Memo<Index>):get()
        end
        -- Rendering and resolving are separate dependencies. Updating a child
        -- refreshes the index but preserves the parent's description, handlers
        -- and other children unless the parent itself read the changed value.
        -- Each render is a new revision even when it returns the same table.
        local description: Memo<{Node}>? = compute(function(): {Node} return { (component.render()) } end)
        local content: Node
        local memo = compute(function(): Index
            if description then
                content = description:get()[1]
                if detach_constant(description) then description = nil end
            end
            local nested = new_index()
            nested.root = component_tree(component, content, {}, nested)
            return nested
        end)
        components[value] = memo
        cached = memo:get()
        if detach_constant(memo) then components[value] = cached end
        return cached
    end
    local function render_component(value: Props, seen: Seen, index: Index): Props
        local component: Component = value.__component
        add_component(index, component.key, component)
        if not component.cache then return component_tree(component, component.render(), seen, index) end
        local cached = cached_tree(value, component)
        for id,node in pairs(cached.ids) do add_id(index, id, node) end
        for _,key in ipairs(cached.order) do add_component(index, key, cached.components[key]) end
        return assert(cached.root)
    end

    local function walk(input: unknown, seen: Seen, index: Index, path: string): any
        if type(input) ~= 'table' then return input end
        local value = input :: Props
        assert(not seen[value], 'cyclic UI description or binding')
        seen[value] = true
        local out: any
        local binding: (() -> unknown)? = value.__binding
        if binding then
            out = walk(binding(), seen, index, path)
        elseif value.__computed or (value.get and value.set) then
            out = walk(value:get(), seen, index, path)
        elseif value.__component then
            out = render_component(value, seen, index)
        else
            if value.kind then
                validate(value, path)
                if value.id then add_id(index, value.id, event_handler(value)) end
            end
            out = table.create(#value)
            for i = 1, #value do
                out[i] = walk(value[i], seen, index, path..'['..i..']')
                assert(out[i] ~= nil, 'UI child cannot resolve to nil')
            end
            for k,v in pairs(value) do
                if type(k)~='number' and not (value.kind and private[k]) then
                    out[k] = if type(v) == 'table' then walk(v, seen, index, path) else v
                end
            end
            if value.kind == 'Toggle' then
                out.checked = value.model:get()
            elseif value.model then
                out.value = value.model:get()
            end
            if same_fields(previous[value], out) then
                out = previous[value]
            else
                previous[value] = out
                if out.kind then immutable[out] = true end
            end
        end
        seen[value] = nil
        return out
    end
    resolve = walk
    local function build(root: {}): Index
        local index = new_index()
        index.root = resolve(root, {}, index, 'root')
        return index
    end
    return build, function(node: {}) return immutable[node] == true end, leaf_changes
end
