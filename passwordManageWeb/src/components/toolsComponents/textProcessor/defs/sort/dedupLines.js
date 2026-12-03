// @Description: 排序-去重 - 全局/相邻去重
// @param input 输入文本
// @param config 配置对象 {mode, ignoreCase, showCount}
// @return 处理后的文本

export default {
  type: 'sort.dedup',
  name: '去重',
  category: 'sort',
  icon: '🔗',
  description: '全局/相邻去重，可选显示次数',
  defaultConfig: {
    mode: 'global', // global | consecutive
    ignoreCase: false,
    showCount: false
  },
  process(input, config) {
    if (!input) return ''
    const { mode, ignoreCase, showCount } = config
    const lines = input.split('\n')
    const key = (line) => ignoreCase ? line.toLowerCase() : line

    if (mode === 'consecutive') {
      const groups = []
      lines.forEach(line => {
        const k = key(line)
        if (groups.length > 0 && groups[groups.length - 1].key === k) {
          groups[groups.length - 1].count++
        } else {
          groups.push({ line, key: k, count: 1 })
        }
      })
      return groups.map(g => showCount
        ? `${String(g.count).padStart(7)} ${g.line}` : g.line).join('\n')
    }

    const seen = new Map()
    const order = []
    lines.forEach(line => {
      const k = key(line)
      if (seen.has(k)) {
        seen.get(k).count++
      } else {
        const entry = { line, key: k, count: 1 }
        seen.set(k, entry)
        order.push(entry)
      }
    })
    return order.map(g => showCount
      ? `${String(g.count).padStart(7)} ${g.line}` : g.line).join('\n')
  }
}
