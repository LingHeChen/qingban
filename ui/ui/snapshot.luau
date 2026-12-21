-- Resolve descriptions once per update. GPUI never calls Luau while painting.
local interactive = {Button=true, Input=true, Slider=true, Toggle=true, Table=true}
local private = {model=true, onClick=true, onChange=true, onRowClick=true}
local accepted = {
    onClick={Button=true}, onChange={Input=true, Slider=true, Toggle=true}, onRowClick={Table=true},
}

local function validate(node, path)
    if interactive[node.kind] or node.id ~= nil or node.onClick ~= nil or node.onChange ~= nil
        or node.model ~= nil or node.onRowClick ~= nil then
        if type(node.id)~='string' or not node.id:find('%S') then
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

local function new_index()
    return {ids={}, components={}, order={}}
end
local function add_component(index, key, spec)
    if index.components[key] then error('duplicate component key: '..key) end
    index.components[key] = spec
    index.order[#index.order+1] = key
end
local function add_id(index, id, node)
    if index.ids[id] then error('duplicate id: '..id) end
    index.ids[id] = node
end

-- Do not publish an application-owned table as a handler. A later render
-- may assign its callbacks in place and then fail validation.
local empty_handler = {}
local function event_handler(node)
    if not interactive[node.kind] then return empty_handler end
    return {kind=node.kind, model=node.model, onClick=node.onClick,
            onChange=node.onChange, onRowClick=node.onRowClick}
end

-- The application owns the input tables. Only the resolved copies are shared.
local function same_fields(old, next_node, skip_children)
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
local function leaf_changes(old, node, patches)
    if rawequal(old, node) then return true end
    if not old or old.kind~=node.kind or old.id~=node.id or #old~=#node then return false end
    if #node==0 then
        if not node.id then return false end
        patches[#patches+1] = node
        return true
    end
    if not same_fields(old, node, true) then return false end
    for i,child in ipairs(node) do
        if not leaf_changes(old[i], child, patches) then return false end
    end
    return true
end

return function(ui, detach_constant)
    local immutable = setmetatable({}, {__mode='k'})
    local previous = setmetatable({}, {__mode='k'})
    local components = setmetatable({}, {__mode='k'})
    local resolve

    local function component_tree(component, description, seen, index)
        local result = resolve(description, seen, index, 'component['..component.key..']')
        assert(type(result)=='table' and result.kind, 'component render must return one UI element')
        local out = {}
        for k,v in pairs(result) do out[k]=v end
        local keys = {component.key}
        for _,key in ipairs(result.__component_keys or {}) do keys[#keys+1] = key end
        out.__component_keys = keys
        immutable[out] = true
        return out
    end
    local function cached_tree(value, component)
        local memo = components[value]
        if memo then
            if memo.root then return memo end
            return memo:get()
        end
        -- Rendering and resolving are separate dependencies. Updating a child
        -- refreshes the index but preserves the parent's description, handlers
        -- and other children unless the parent itself read the changed value.
        -- Each render is a new revision even when it returns the same table.
        local description = ui.memo(function() return { (component.render()) } end)
        local content
        memo = ui.memo(function()
            if description then
                content = description:get()[1]
                if detach_constant(description) then description = nil end
            end
            local nested = new_index()
            nested.root = component_tree(component, content, {}, nested)
            return nested
        end)
        components[value] = memo
        local cached = memo:get()
        if detach_constant(memo) then components[value] = cached end
        return cached
    end
    local function render_component(value, seen, index)
        local component = value.__component
        add_component(index, component.key, component)
        if not component.cache then return component_tree(component, component.render(), seen, index) end
        local cached = cached_tree(value, component)
        for id,node in pairs(cached.ids) do add_id(index, id, node) end
        for _,key in ipairs(cached.order) do add_component(index, key, cached.components[key]) end
        return cached.root
    end

    resolve = function(value, seen, index, path)
        if type(value) ~= 'table' then return value end
        assert(not seen[value], 'cyclic UI description or binding')
        seen[value] = true
        local out
        if value.__binding then
            out = resolve(value.__binding(), seen, index, path)
        elseif value.__computed or (value.get and value.set) then
            out = resolve(value:get(), seen, index, path)
        elseif value.__component then
            out = render_component(value, seen, index)
        else
            if value.kind then
                validate(value, path)
                if value.id then add_id(index, value.id, event_handler(value)) end
            end
            out = table.create(#value)
            for i,v in ipairs(value) do
                out[i] = resolve(v, seen, index, path..'['..i..']')
                assert(out[i] ~= nil, 'UI child cannot resolve to nil')
            end
            for k,v in pairs(value) do
                if type(k)~='number' and not (value.kind and private[k]) then
                    out[k] = if type(v) == 'table' then resolve(v, seen, index, path) else v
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
    local function build(root)
        local index = new_index()
        index.root = resolve(root, {}, index, 'root')
        return index
    end
    return build, function(node) return immutable[node] == true end, leaf_changes
end
