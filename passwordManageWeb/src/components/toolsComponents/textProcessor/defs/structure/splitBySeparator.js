// @Description: 结构-按分隔符拆分 - 将每行按分隔符拆分为多行
// @param input 输入文本
// @param config 配置对象 {separator, keepOriginal}
// @return 处理后的文本

export default {
  type: 'structure.splitBySeparator',
  name: '按分隔符拆分',
  category: 'structure',
  icon: '📂',
  description: '将每行按分隔符拆分为多行',
  defaultConfig: {
    separator: ',',
    keepOriginal: false
  },
  process(input, config) {
    if (!input) return ''
    const { separator, keepOriginal } = config
    const lines = input.split('\n')
    const result = []

    lines.forEach(line => {
      if (keepOriginal) result.push(line)
      const parts = line.split(separator)
      parts.forEach(part => {
        if (part !== '') result.push(part)
      })
    })

    return result.join('\n')
  }
}
