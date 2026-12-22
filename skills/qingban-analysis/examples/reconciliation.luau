-- 同序无表头的 D、E 列。run_analysis.selections 只传这两块选区。正数表示应收高于实收。
local region: string = 'selection'
local t = qb.read(region,{types={D='decimal:2',E='decimal:2'}})
return t:filter(col('D'):different(col('E')))
        :calculate('差额','D','-','E')
        :agg({n=count(),paired=count('差额'),gap=sum('差额')})
