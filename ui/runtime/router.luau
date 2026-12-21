--!strict
export type Params = {[string]: number | string}
export type Entry = {name: string, params: Params}
export type Current = {
    root: {}, entry: Entry, history: {Entry}, scope: number, name: string, title: string,
}
export type Router = {
    current: (Router) -> Current?,
    go: (Router, string, Params?) -> (),
    back: (Router) -> (),
    mount: (Router, Route) -> (),
    export: (Router) -> {Entry},
    restore: (Router, {Entry}) -> (),
}
export type Page = {title: string?, setup: ({data: {}, params: Params, router: Router}) -> {}}
export type Route = {name: string, path: string?, params: {[string]: "int" | "string"}?, page: Page}
export type Options = {routes: {Route}, initial: string, params: Params?, data: {}?}
type State<T> = {get: (State<T>) -> T, set: (State<T>, T) -> ()}

-- Navigation is a state write. Failed events restore both the page and its history.
local function is_integer(value: unknown): boolean
    return type(value) == 'number' and value == math.floor(value)
        and math.abs(value) <= 9007199254740991
end

return function(state: <T>(T) -> State<T>, spec: Options, prepare: (Current) -> (() -> ())?): Router
    local router = {} :: Router
    local routes: {[string]: Route} = {}
    local paths: {[string]: boolean} = {}
    local function check(route: Route, dynamic: boolean?)
        assert(type(route.page.setup) == 'function', 'page.setup required')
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
        local path = assert(route.path)
        assert(not paths[path], 'duplicate route path: '..path)
        routes[route.name], paths[path] = route, true
    end
    local registry = state(routes)
    local navigation = state(nil :: Current?)
    local function entry(name: string, supplied: Params?): Entry
        local route = assert(registry:get()[name], 'unknown route: '..tostring(name))
        local params: Params = supplied or {}
        local checked: Params = {}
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
    local function show(next_entry: Entry, history: {Entry})
        local page = registry:get()[next_entry.name].page
        local root = page.setup{data=spec.data or {}, params=table.clone(next_entry.params), router=router}
        generation = generation + 1
        local next_page: Current = {
            root=root, entry=next_entry, history=history, scope=generation,
            name=next_entry.name, title=page.title or next_entry.name,
        }
        local publish = prepare(next_page)
        navigation:set(next_page)
        if publish then publish() end
    end
    function router.current(_: Router): Current? return navigation:get() end
    function router.go(self: Router, name: string, params: Params?)
        local current = self:current()
        local history = current and table.clone(current.history) or {}
        if current then
            assert(#history < 256, 'navigation history limit exceeded')
            history[#history+1] = current.entry
        end
        show(entry(name, params), history)
    end
    function router.back(self: Router)
        local current = self:current()
        if not current or #current.history == 0 then return end
        local history = table.clone(current.history)
        local previous = table.remove(history)
        show(assert(previous), history)
    end
    function router.mount(_: Router, route: Route)
        check(route, true)
        local next_routes = table.clone(registry:get())
        assert(not next_routes[route.name], 'route already exists')
        if route.path then
            for _,existing in pairs(next_routes) do
                assert(route.path ~= existing.path, 'duplicate route path: '..route.path)
            end
        end
        next_routes[route.name] = route
        registry:set(next_routes)
    end
    function router.export(self: Router): {Entry}
        local current = assert(self:current())
        local stack: {Entry} = {}
        for i,item in ipairs(current.history) do
            stack[i] = {name=item.name, params=table.clone(item.params)}
        end
        stack[#stack+1] = {name=current.name, params=table.clone(current.entry.params)}
        return stack
    end
    function router.restore(_: Router, stack: {Entry})
        assert(#stack <= 257, 'navigation history limit exceeded')
        local history: {Entry} = {}
        for i,item in ipairs(stack) do history[i] = entry(item.name, item.params) end
        local current = assert(table.remove(history), 'empty navigation stack')
        local previous = navigation:get()
        if previous and #previous.history == 0 and #history == 0 and previous.name == current.name
            and not next(previous.entry.params) and not next(current.params) then return end
        show(current, history)
    end
    router:go(spec.initial, spec.params)
    return router
end
