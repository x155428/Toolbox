// @Description: 筛选-上下N行 - 保留匹配行及前后N行上下文
// @param input 输入文本
// @param config 配置对象 {pattern, regex, ignoreCase, before, after}
// @return 处理后的文本

export default {
  type: 'filter.contextLines',
  name: '上下N行',
  category: 'filter',
  icon: '🎯',
  description: '保留匹配行及前后N行上下文',
  defaultConfig: {
    pattern: '',
    regex: false,
    ignoreCase: false,
    before: 0,
    after: 0
  },
  process(input, config) {
    if (!input) return ''
    const { pattern, regex, ignoreCase, before, after } = config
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
    const matchIdx = []
    lines.forEach((line, i) => {
      if (matcher(line)) matchIdx.push(i)
    })

    if (matchIdx.length === 0) return ''

    const includeSet = new Set()
    matchIdx.forEach(idx => {
      for (let i = Math.max(0, idx - before); i <= Math.min(lines.length - 1, idx + after); i++) {
        includeSet.add(i)
      }
    })

    return lines.filter((_, i) => includeSet.has(i)).join('\n')
  }
}
