-- This file only builds descriptions. No cells or OS handles are exposed.
local frames, fields = {}, {}
local frame = {__index = frames}
local field = {__index = fields}
local function list(...)
    if select("#", ...) == 1 and type((...)) == "table" then return (...) end
    return {...}
end
local function col(name: string)
    assert(type(name) == "string", "col expects a column name")
    return setmetatable({column = name}, field)
end
local function op(query, kind, spec)
    spec.prev, spec.op = query, kind
    return setmetatable(spec, frame)
end
local function read(input: string, options: {}?)
    return op(nil, "read", {input = input, options = options or {}})
end
for method, symbol in pairs({
    eq="==", ne="!=", lt="<", le="<=", gt=">", ge=">=", different="different",
    contains="contains", starts_with="starts_with", is_null="is_null", not_null="not_null"
}) do
    fields[method] = function(self, value)
        return {column=self.column, test=symbol, arg=value}
    end
end
function frames:filter(condition, test, value)
    if type(condition) == "string" then
        condition = {column=condition, test=test, arg=value}
    end
    return op(self,"filter",{condition=condition})
end
function frames:select(...) return op(self,"select",{names=list(...)}) end
function frames:distinct(...) return op(self,"distinct",{names=list(...)}) end
function frames:group_by(...)
    local names = list(...)
    assert(#names > 0, "group_by requires at least one column")
    return {agg=function(_, measures) return op(self,"agg",{names=names,measures=measures}) end}
end
function frames:agg(measures) return op(self,"agg",{names={},measures=measures}) end
function frames:sort(name,direction) return op(self,"sort",{name=name,direction=direction or "asc"}) end
function frames:limit(n) return op(self,"limit",{n=n}) end
function frames:union_all(rhs) return op(self,"union",{rhs=rhs}) end
function frames:join(rhs,keys,how)
    return op(self,"join",{rhs=rhs,names=list(keys),how=how or "left"})
end
function frames:calculate(name,left,operator,right)
    return op(self,"calc",{name=name,left=left,operator=operator,right=right})
end
function frames:show() return self end
local api = {qb={read=read}, col=col}
for _,name in ipairs({"count","sum","avg","min","max"}) do
    api[name] = function(column)
        return {fn=name, column=column}
    end
end
return api
