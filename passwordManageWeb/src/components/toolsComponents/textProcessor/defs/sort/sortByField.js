// @Description: 排序-按字段排序 - 按分隔符后第N列排序
// @param input 输入文本
// @param config 配置对象 {separator, field, mode, order}
// @return 处理后的文本

export default {
  type: 'sort.sortByField',
  name: '按字段排序',
  category: 'sort',
  icon: '📊',
  description: '按分隔符后指定字段排序',
  defaultConfig: {
    separator: ',',
    field: 1,
    mode: 'dictionary', // dictionary | numeric
    order: 'asc'
  },
  process(input, config) {
    if (!input) return ''
    const { separator, field, mode, order } = config
    const fieldNum = parseInt(field, 10) || 1
    const lines = input.split('\n')
    const arr = lines.map((line, idx) => ({ line, idx }))

    const sortKey = (line) => {
      const parts = line.split(separator)
      return parts[fieldNum - 1] || ''
    }

    const compare = (a, b) => {
      const ka = sortKey(a.line)
      const kb = sortKey(b.line)
      let result
      if (mode === 'numeric') {
        result = (parseFloat(ka) || 0) - (parseFloat(kb) || 0)
      } else {
        result = ka.localeCompare(kb)
      }
      return order === 'asc' ? result : -result
    }

    arr.sort(compare)
    return arr.map(item => item.line).join('\n')
  }
}
