// @Description: 筛选-去空行 - 删除空行或仅含空白字符的行
// @param input 输入文本
// @param config 配置对象 {trimOnly}
// @return 处理后的文本

export default {
  type: 'filter.removeBlank',
  name: '去空行',
  category: 'filter',
  icon: '🗑️',
  description: '删除空行或仅含空白字符的行',
  defaultConfig: {
    trimOnly: false
  },
  process(input, config) {
    if (!input) return ''
    const { trimOnly } = config
    const lines = input.split('\n')
    const result = lines.filter(line => {
      if (trimOnly) return line.trim() !== ''
      return line !== ''
    })
    return result.join('\n')
  }
}
