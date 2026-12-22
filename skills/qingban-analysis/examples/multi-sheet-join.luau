-- 同一工作簿的订单和回款表，订单单号已验证唯一。按实际金额精度调整 decimal:2。
local orders = qb.read('data',{sheet='订单',columns={'单号','应收'},
    types={['单号']='text',['应收']='decimal:2'}})
local receipts = qb.read('data',{sheet='回款',columns={'单号','实收'},
    types={['单号']='text',['实收']='decimal:2'}})
local due = orders:filter(col('单号'):not_null())
local paid = receipts:filter(col('单号'):not_null()):group_by('单号')
    :agg({parts=count(),valid=count('实收'),received=sum('实收')})
local keys = due:group_by('单号'):agg({hits=count()})
local unmatched = paid:join(keys,{'单号'},'left'):filter(col('hits'):is_null())
local matched = due:join(paid,{'单号'},'left')
local complete = matched:filter(col('parts'):eq(col('valid')))
    :filter(col('应收'):not_null()):calculate('gap','应收','-','received')
return {
    orders=orders:agg({rows=count(),keys=count('单号')}),
    receipts=receipts:agg({rows=count(),keys=count('单号')}),
    extra=unmatched:agg({keys=count(),parts=sum('parts')}),
    missing=matched:filter(col('parts'):is_null()):agg({n=count()}),
    comparable=complete:agg({n=count()}),
    differences=complete:filter(col('gap'):ne(0)):agg({n=count(),net=sum('gap')})
}
