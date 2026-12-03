// @Description: 筛选-行号筛选 - 按行号范围保留行
// @param input 输入文本
// @param config 配置对象 {range, mode}
// @return 处理后的文本

export default {
  type: 'filter.lineNumber',
  name: '行号筛选',
  category: 'filter',
  icon: '🔢',
  description: '按行号范围筛选行（如 3-10, 20, 25-）',
  defaultConfig: {
    range: '',
    mode: 'keep' // keep | remove
  },
  process(input, config) {
    if (!input) return ''
    const { range, mode } = config
    if (!range) return input

    const lines = input.split('\n')
    const keepSet = parseLineRange(range)

    const result = lines.filter((line, i) => {
      const lineNum = i + 1
      const inRange = keepSet.has(lineNum)
      return mode === 'keep' ? inRange : !inRange
    })
    return result.join('\n')
  }
}

// @Description: 解析行号范围字符串，支持 1,3,5-10,25- 格式
// @param range 范围字符串
// @return 行号集合 Set
function parseLineRange(range) {
  const set = new Set()
  const parts = range.split(',')
  parts.forEach(part => {
    part = part.trim()
    if (part.includes('-')) {
      const [startStr, endStr] = part.split('-')
      const start = parseInt(startStr, 10)
      const end = parseInt(endStr, 10)
      if (!isNaN(start)) {
        const e = isNaN(end) ? Infinity : end
        for (let i = Math.max(1, start); i <= e; i++) set.add(i)
      }
    } else {
      const num = parseInt(part, 10)
      if (!isNaN(num) && num >= 1) set.add(num)
    }
  })
  return set
}
