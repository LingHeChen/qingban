-- Lazy computed graph shared by bindings, cached components and queries.
return function(ui, record_write)
    local collecting
    local evaluate
    -- Epoch is only a guard for writes during evaluation, not a global cache key.
    local epoch = 0
    local batch_depth = 0
    local pending = {}
    local function subscribers() return setmetatable({}, { __mode = 'k' }) end
    -- Weak reverse edges prevent long-lived state from retaining unmounted pages.
    local propagation_queue = {}
    local function propagate(source)
        local queue = propagation_queue
        queue[1] = source
        local index, tail = 1, 1
        while index <= tail do
            local node = queue[index]
            queue[index] = nil
            index = index + 1
            for dependent in pairs(node.subscribers) do
                if not dependent.disposed and not dependent.dirty then
                    dependent.dirty = true
                    tail = tail + 1
                    queue[tail] = dependent
                end
            end
        end
    end
    -- A known changed input needs evaluation, not another dependency-validation pass.
    local function force_direct(source)
        for dependent in pairs(source.subscribers) do
            if not dependent.disposed then dependent.forced = true end
        end
    end
    local function flush()
        local sources = pending
        pending = {}
        for source in pairs(sources) do propagate(source) end
    end
    local function changed(source)
        epoch = epoch + 1
        if batch_depth > 0 then pending[source] = true else propagate(source) end
    end
    local pack_args = table.pack or function(...) return { n = select('#', ...), ... } end
    local unpack_args = table.unpack or unpack
    function ui.batch(fn, ...)
        assert(type(fn) == 'function', 'batch expects function')
        batch_depth = batch_depth + 1
        local result = pack_args(pcall(fn, ...))
        batch_depth = batch_depth - 1
        if batch_depth == 0 then flush() end
        if not result[1] then error(result[2], 0) end
        return unpack_args(result, 2, result.n)
    end
    function ui.state(value)
        local state = { version = 0, subscribers = subscribers() }
        function state:get()
            if collecting then collecting[self] = self.version end
            return value
        end
        function state:set(next_value)
            if not rawequal(value, next_value) then
                record_write(self, value)
                value = next_value
                self.version = self.version + 1
                force_direct(self)
                changed(self)
            end
        end
        return state
    end
    function ui.computed(fn)
        assert(type(fn) == 'function', 'computed expects function')
        return { __computed = fn, version = 0, subscribers = subscribers(), dirty = true }
    end
    local function validate_dependencies(computed)
        if not computed.ready then return false end
        for dependency, version in pairs(computed.dependencies or {}) do
            if dependency.__computed then evaluate(dependency) end
            if dependency.version ~= version then return false end
        end
        return true
    end
    local function replace_dependencies(computed, dependencies)
        for dependency in pairs(computed.dependencies or {}) do
            if dependencies[dependency] == nil then dependency.subscribers[computed] = nil end
        end
        local previous = computed.dependencies
        for dependency in pairs(dependencies) do
            if not previous or previous[dependency] == nil then
                dependency.subscribers[computed] = true
            end
        end
        computed.dependencies = dependencies
        if previous then
            for dependency in pairs(previous) do previous[dependency] = nil end
        end
        computed.spare_dependencies = previous
    end
    evaluate = function(computed)
        assert(not computed.disposed, 'computed is disposed')
        assert(not computed.running, 'cyclic computed dependency')
        -- Explicit reads inside a batch observe all preceding writes.
        if next(pending) then flush() end
        if computed.ready and not computed.dirty then
            if collecting then collecting[computed] = computed.version end
            return computed.value
        end
        local started_epoch = epoch
        local parent = collecting
        local valid = false
        if computed.ready and not computed.forced then
            computed.running = true
            collecting = nil
            local ok
            ok, valid = pcall(validate_dependencies, computed)
            collecting = parent
            computed.running = false
            if not ok then error(valid, 0) end
        end
        if not valid then
            collecting = computed.spare_dependencies or {}
            computed.forced = false
            computed.running = true
            local ok, result
            if _profile_compute then
                ok, result = pcall(_profile_compute, computed.__computed)
            else
                ok, result = pcall(computed.__computed)
            end
            local dependencies = collecting
            collecting = parent
            computed.running = false
            -- Keep previous edges on failure; dirty ensures explicit retry is possible.
            if not ok then
                for dependency in pairs(dependencies) do dependencies[dependency] = nil end
                computed.spare_dependencies = dependencies
                computed.forced = true
                error(result, 0)
            end
            local value_changed = not computed.ready or not rawequal(computed.value, result)
            replace_dependencies(computed, dependencies)
            computed.value = result
            computed.ready = true
            if value_changed then
                computed.version = computed.version + 1
                force_direct(computed)
            end
        end
        -- Writes during evaluation may precede subscription registration. Stay dirty
        -- and invalidate dependents so a subsequent read retries rather than caching stale data.
        computed.dirty = started_epoch ~= epoch
        if computed.dirty then propagate(computed) end
        if collecting then collecting[computed] = computed.version end
        return computed.value
    end
    function ui.invalidate(computed)
        assert(computed.__computed and not computed.disposed, 'expected live computed')
        computed.ready = false
        computed.dirty = true
        changed(computed)
    end
    function ui.dispose(computed)
        assert(computed.__computed, 'expected computed')
        if computed.disposed then return end
        assert(not computed.running, 'cannot dispose running computed')
        changed(computed)
        for dependency in pairs(computed.dependencies or {}) do
            dependency.subscribers[computed] = nil
        end
        computed.dependencies, computed.spare_dependencies, computed.value = nil, nil, nil
        computed.ready, computed.dirty, computed.disposed = false, true, true
    end
    local computed_mt = { __index = {
        get = function(self) return evaluate(self) end,
        dispose = function(self) return ui.dispose(self) end,
    } }
    local make_computed = ui.computed
    function ui.computed(fn) return setmetatable(make_computed(fn), computed_mt) end
    -- A private component memo with no inputs can never be invalidated
    -- explicitly. Remove the read from the enclosing collection before that
    -- collection is committed. Public computed values always stay observable.
    return evaluate, function(node)
        if next(node.dependencies) or node.dirty then return false end
        if collecting then collecting[node] = nil end
        return true
    end
end
