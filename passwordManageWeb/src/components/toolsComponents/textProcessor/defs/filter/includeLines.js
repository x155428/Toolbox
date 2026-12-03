// @Description: 筛选-包含行 - 保留匹配指定条件的行
// @param input 输入文本
// @param config 配置对象 {pattern, regex, ignoreCase, mode}
// @return 处理后的文本

export default {
  type: 'filter.includeLines',
  name: '包含行',
  category: 'filter',
  icon: '🔍',
  description: '保留包含指定文本或正则的行',
  defaultConfig: {
    pattern: '',
    regex: false,
    ignoreCase: false,
    mode: 'include' // include | exclude
  },
  process(input, config) {
    if (!input) return ''
    const { pattern, regex, ignoreCase, mode } = config
    if (!pattern) return input

    let matcher
    if (regex) {
      try {
        const flags = ignoreCase ? 'gi' : 'g'
        const re = new RegExp(pattern, flags)
        matcher = (line) => {
          re.lastIndex = 0
          return re.test(line)
        }
      } catch {
        return input
      }
    } else {
      const target = ignoreCase ? pattern.toLowerCase() : pattern
      matcher = (line) => {
        const l = ignoreCase ? line.toLowerCase() : line
        return l.includes(target)
      }
    }

    const lines = input.split('\n')
    const result = lines.filter((line, i) => {
      const matched = matcher(line)
      return mode === 'include' ? matched : !matched
    })
    return result.join('\n')
  }
}
