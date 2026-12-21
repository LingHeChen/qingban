--!strict
-- 运行示例见 README.md。编号保留前导零，金额保留两位小数。
local source: string = "orders"
local orders = qb.read(source, {
    columns = {"订单号", "活动", "应收", "实收"},
    types = {["订单号"]="text", ["应收"]="decimal:2", ["实收"]="decimal:2"}
})
local diff = orders
    :filter(col("应收"):different(col("实收")))
    :calculate("差额", "应收", "-", "实收")

return {
    summary = diff:agg({
        ["异常单数"] = count(),
        ["可计算单数"] = count("差额"),
        ["差额合计"] = sum("差额")
    }),
    by_event = diff:group_by("活动"):agg({
        ["异常单数"] = count(),
        ["差额合计"] = sum("差额")
    }):sort("差额合计", "desc"),
    detail = diff:sort("差额", "desc")
}
