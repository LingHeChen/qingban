--!strict
-- Only describe a query. Rust validates the plan before accessing any cell.
type Options = {
    sheet: (string | number)?, header: number?, columns: {string}?,
    types: {[string]: string}?, encoding: string?, delimiter: string?,
}
type Scalar = number | string | {column: string}
type Condition = {column: string, test: string, arg: Scalar?}
type Measures = {[string]: {fn: string, column: string?}}
type Op = "read" | "filter" | "select" | "distinct" | "agg" | "sort" | "limit" | "union" | "join" | "calc"
type Plan = {
    prev: Plan?, op: Op?, input: string?, options: Options?, condition: Condition?,
    names: {string}?, measures: Measures?, name: string?, direction: string?, n: number?,
    rhs: Plan?, how: string?, left: string?, operator: string?, right: string?,
}

local frames, fields = {}, {}
local frame = {__index = frames}
local field = {__index = fields}
local function list(...: string | {string}): {string}
    local first = ...
    if select("#", ...) == 1 and type(first) == "table" then return first end
    return {...} :: {string}
end
local function col(name: string)
    assert(type(name) == "string", "col expects a column name")
    return setmetatable({column = name}, field)
end
local function op(query: Plan?, kind: Op, spec: Plan)
    spec.prev, spec.op = query, kind
    return setmetatable(spec, frame)
end
local function read(input: string, options: Options?)
    return op(nil, "read", {input = input, options = options or {}})
end
local comparisons: {[string]: string} = {
    eq="==", ne="!=", lt="<", le="<=", gt=">", ge=">=", different="different",
    contains="contains", starts_with="starts_with", is_null="is_null", not_null="not_null"
}
for method, symbol in pairs(comparisons) do
    fields[method] = function(self: {column: string}, value: Scalar?): Condition
        return {column=self.column, test=symbol, arg=value}
    end
end
function frames:filter(condition: string | Condition, test: string?, value: Scalar?)
    local predicate: Condition = if type(condition) == "string"
        then {column=condition, test=assert(test, "filter expects a comparison"), arg=value}
        else condition
    return op(self,"filter",{condition=predicate})
end
function frames:select(...: string | {string}) return op(self,"select",{names=list(...)}) end
function frames:distinct(...: string | {string}) return op(self,"distinct",{names=list(...)}) end
function frames:group_by(...: string | {string})
    local names = list(...)
    assert(#names > 0, "group_by requires at least one column")
    return {agg=function(_, measures: Measures) return op(self,"agg",{names=names,measures=measures}) end}
end
function frames:agg(measures: Measures) return op(self,"agg",{names={},measures=measures}) end
function frames:sort(name: string, direction: string?)
    return op(self,"sort",{name=name,direction=direction or "asc"})
end
function frames:limit(n: number) return op(self,"limit",{n=n}) end
function frames:union_all(rhs: Plan) return op(self,"union",{rhs=rhs}) end
function frames:join(rhs: Plan, keys: string | {string}, how: string?)
    return op(self,"join",{rhs=rhs,names=list(keys),how=how or "left"})
end
function frames:calculate(name: string, left: string, operator: string, right: string)
    return op(self,"calc",{name=name,left=left,operator=operator,right=right})
end
function frames:show() return self end
local api = {qb={read=read}, col=col}
for _,name in ipairs({"count","sum","avg","min","max"}) do
    api[name] = function(column: string?)
        return {fn=name, column=column}
    end
end
return api
