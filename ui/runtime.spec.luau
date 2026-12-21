--!strict
-- Executed inside the same sandbox and with the same precompiled modules as the app.
local ui = require("./native-ui")
local source = ui.state(1)
local even = ui.computed(function() return source:get() % 2 == 0 end)
local evaluations = 0
local label = ui.memo(function()
    evaluations += 1
    return if even:get() then "偶数" else "奇数"
end)
assert(label:get() == "奇数")
source:set(3)
assert(label:get() == "奇数" and evaluations == 1)
ui.batch(function()
    source:set(4)
    assert(label:get() == "偶数")
    source:set(6)
end)
assert(label:get() == "偶数" and evaluations == 2)
ui.invalidate(label)
assert(label:get() == "偶数" and evaluations == 3)
label:dispose()
assert(not pcall(function() label:get() end))
even:dispose()

local clicked = ui.state(0)
local home = ui.page{setup=function(ctx)
    return ui.Button{id="open", onClick=function()
        clicked:set(clicked:get()+1)
        ctx.router:go("order", {id=42})
    end}
end}
local order = ui.page{setup=function(ctx)
    return ui.Text{id="order", text=tostring(ctx.params.id)}
end}
local app = ui.app{initial="home", routes={
    ui.route{name="home", path="/", page=home},
    ui.route{name="order", path="/order/:id", params={id="int"}, page=order},
}}
local router = assert(app.router)
local initial = router:export()
assert(app.snapshot().id == "open")
app.begin()
app.dispatch("open", "")
assert(app.snapshot().text == "42")
assert(app.rollback() == "" and clicked:get() == 0)
assert(app.snapshot().id == "open")
app.begin()
app.dispatch("open", "")
assert(app.snapshot().text == "42" and not app.advance())
app.finish()
assert(not pcall(app.dispatch, "open", "") and clicked:get() == 1)
local stack = router:export()
stack[2].params.id = 99
assert(router:export()[2].params.id == 42)
for _, bad in ipairs({1.5, math.huge, 9007199254740992}) do
    assert(not pcall(function() router:go("order", {id=bad}) end))
end
assert(app.snapshot().text == "42")
router:restore(initial)
assert(app.snapshot().id == "open")
router:restore(stack)
assert(app.snapshot().text == "99")
router:back()
assert(app.snapshot().id == "open")
