// @Description: 结构-取字段 - 按分隔符提取指定字段拼接
// @param input 输入文本
// @param config 配置对象 {separator, fields, complement, outputSeparator}
// @return 处理后的文本

export default {
  type: 'structure.extractFields',
  name: '取字段',
  category: 'structure',
  icon: '🎯',
  description: '按分隔符提取指定字段拼接为结果',
  defaultConfig: {
    separator: ',',
    fields: '1',
    complement: false,
    outputSeparator: ''
  },
  process(input, config) {
    if (!input) return ''
    const { separator, fields, complement, outputSeparator } = config
    const outSep = outputSeparator !== '' ? outputSeparator : separator
    const fieldSet = parseFieldSpec(fields)

    return input.split('\n').map(line => {
      const parts = line.split(separator)
      const selected = []
      parts.forEach((part, idx) => {
        const fieldNum = idx + 1
        const isSelected = fieldSet.has(fieldNum)
        if (complement ? !isSelected : isSelected) {
          selected.push(part)
        }
      })
      return selected.join(outSep)
    }).join('\n')
  }
}

// @Description: 解析字段规格，支持 1,3,5 和 2-4 格式
// @param spec 字段规格字符串
// @return 字段索引集合 Set
function parseFieldSpec(spec) {
  const set = new Set()
  const parts = String(spec).split(',')
  parts.forEach(part => {
    part = part.trim()
    if (part.includes('-')) {
      const [start, end] = part.split('-').map(Number)
      if (!isNaN(start) && !isNaN(end)) {
        for (let i = Math.max(1, start); i <= end; i++) set.add(i)
      }
    } else {
      const num = Number(part)
      if (!isNaN(num) && num >= 1) set.add(num)
    }
  })
  return set
}
