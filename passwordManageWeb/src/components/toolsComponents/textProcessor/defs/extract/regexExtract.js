// @Description: 提取-正则提取 - 提取所有正则匹配项
// @param input 输入文本
// @param config 配置对象 {pattern, group, ignoreCase}
// @return 处理后的文本

export default {
  type: 'extract.regex',
  name: '正则提取',
  category: 'extract',
  icon: '🎯',
  description: '提取所有正则匹配项，每项一行',
  defaultConfig: {
    pattern: '',
    group: 0,
    ignoreCase: false
  },
  process(input, config) {
    if (!input) return ''
    const { pattern, group, ignoreCase } = config
    if (!pattern) return ''

    try {
      const flags = ignoreCase ? 'gi' : 'g'
      const re = new RegExp(pattern, flags)
      const results = []
      let match
      while ((match = re.exec(input)) !== null) {
        const g = parseInt(group, 10) || 0
        if (match[g] !== undefined) {
          results.push(match[g])
        }
        if (match.index === re.lastIndex) re.lastIndex++
      }
      return results.join('\n')
    } catch {
      return ''
    }
  }
}
