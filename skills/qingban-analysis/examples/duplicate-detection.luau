-- 选区 s1 含表头。只需汇总时移除 examples，避免返回单号。
local t = qb.read('s1',{header=1,columns={'单号'},types={['单号']='text'}})
local dup = t:filter(col('单号'):not_null())
    :group_by('单号'):agg({n=count()}):filter(col('n'):gt(1))
return {
    input=t:agg({rows=count(),valid=count('单号')}),
    summary=dup:agg({groups=count(),affected=sum('n')}),
    examples=dup:sort('n','desc'):limit(5)
}
