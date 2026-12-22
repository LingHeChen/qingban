-- 整本授权，明细表含商户和金额。按净额降序，排除空商户和空金额。
local t = qb.read('data',{sheet='明细',columns={'商户','金额'},
    types={['商户']='text',['金额']='decimal:2'}})
local valid = t:filter(col('商户'):not_null()):filter(col('金额'):not_null())
local totals = valid:group_by('商户'):agg({n=count(),total=sum('金额')})
return {
    input=t:agg({n=count()}),
    base=valid:agg({n=count(),total=sum('金额')}),
    top=totals:sort('total','desc'):limit(10)
}
