-- Navigation is a state write. Failed events restore both the page and its history.
local function is_integer(value)
    if math.type then return math.type(value) == 'integer' end
    return type(value) == 'number' and value == math.floor(value)
        and math.abs(value) <= 9007199254740991
end

local function copy(t)
    local result = {}
    for k,v in pairs(t) do result[k] = v end
    return result
end

return function(ui, spec, prepare)
    local router, routes, paths = {}, {}, {}
    local function check(route, dynamic)
        ui.page(route.page)
        assert(type(route.name) == 'string' and route.name ~= '', 'route.name required')
        if not dynamic or route.path then
            assert(type(route.path) == 'string' and route.path:sub(1,1) == '/', 'absolute route.path required')
            for name in route.path:gmatch(':([%w_]+)') do
                assert(route.params and route.params[name], 'path parameter needs schema: '..name)
            end
        end
        for _,kind in pairs(route.params or {}) do
            assert(kind == 'int' or kind == 'string', 'unsupported route param type')
        end
    end
    for _,route in ipairs(spec.routes) do
        check(route)
        assert(not routes[route.name], 'duplicate route name: '..route.name)
        assert(not paths[route.path], 'duplicate route path: '..route.path)
        routes[route.name], paths[route.path] = route, true
    end
    local registry = ui.state(routes)
    local navigation = ui.state(nil)
    local function entry(name, params)
        local route = assert(registry:get()[name], 'unknown route: '..tostring(name))
        params = params or {}
        local checked = {}
        for key,kind in pairs(route.params or {}) do
            local value = params[key]
            assert((kind == 'int' and is_integer(value)) or (kind == 'string' and type(value) == 'string'),
                'invalid route parameter: '..key)
            checked[key] = value
        end
        for key in pairs(params) do
            assert(route.params and route.params[key], 'unknown route parameter: '..key)
        end
        return {name=name, params=checked}
    end
    local generation = 0
    local function show(next_entry, history)
        local page = registry:get()[next_entry.name].page
        local root = page.setup{data=spec.data or {}, params=copy(next_entry.params), router=router}
        generation = generation + 1
        local next_page = {
            root=root, entry=next_entry, history=history, scope=generation,
            name=next_entry.name, title=page.title or next_entry.name,
        }
        local publish = prepare(next_page)
        navigation:set(next_page)
        if publish then publish() end
    end
    function router:current() return navigation:get() end
    function router:go(name, params)
        local current = self:current()
        local history = current and copy(current.history) or {}
        if current then
            assert(#history < 256, 'navigation history limit exceeded')
            history[#history+1] = current.entry
        end
        show(entry(name, params), history)
    end
    function router:back()
        local current = self:current()
        if #current.history == 0 then return end
        local history = copy(current.history)
        local previous = table.remove(history)
        show(previous, history)
    end
    function router:mount(route)
        check(route, true)
        local next_routes = copy(registry:get())
        assert(not next_routes[route.name], 'route already exists')
        if route.path then
            for _,existing in pairs(next_routes) do
                assert(route.path ~= existing.path, 'duplicate route path: '..route.path)
            end
        end
        next_routes[route.name] = route
        registry:set(next_routes)
    end
    function router:export()
        local current = self:current()
        local stack = copy(current.history)
        stack[#stack+1] = current.entry
        return stack
    end
    function router:restore(stack)
        local history = {}
        for i,item in ipairs(stack) do history[i] = entry(item.name, item.params) end
        local current = assert(table.remove(history), 'empty navigation stack')
        if #history == 0 and current.name == spec.initial and not next(current.params) then return end
        show(current, history)
    end
    router:go(spec.initial, spec.params)
    return router
end
