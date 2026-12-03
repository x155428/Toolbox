// @Description: 结构-合并多行 - 将连续N行合并为一行
// @param input 输入文本
// @param config 配置对象 {lineCount, separator}
// @return 处理后的文本

export default {
  type: 'structure.mergeLines',
  name: '合并多行',
  category: 'structure',
  icon: '🔗',
  description: '将连续N行合并为一行',
  defaultConfig: {
    lineCount: 2,
    separator: ''
  },
  process(input, config) {
    if (!input) return ''
    const count = parseInt(config.lineCount, 10) || 1
    if (count <= 1) return input
    const sep = config.separator || ''

    const lines = input.split('\n')
    const result = []
    for (let i = 0; i < lines.length; i += count) {
      result.push(lines.slice(i, i + count).join(sep))
    }
    return result.join('\n')
  }
}
