// @Description: 筛选-长度筛选 - 按行长度范围筛选
// @param input 输入文本
// @param config 配置对象 {minLen, maxLen, mode}
// @return 处理后的文本

export default {
  type: 'filter.lengthFilter',
  name: '长度筛选',
  category: 'filter',
  icon: '📏',
  description: '按行长度范围筛选行',
  defaultConfig: {
    minLen: '',
    maxLen: '',
    mode: 'keep' // keep | remove
  },
  process(input, config) {
    if (!input) return ''
    const { minLen, maxLen, mode } = config
    const min = minLen !== '' && minLen !== null ? parseInt(minLen, 10) : 0
    const max = maxLen !== '' && maxLen !== null ? parseInt(maxLen, 10) : Infinity

    const lines = input.split('\n')
    const result = lines.filter(line => {
      const len = line.length
      const inRange = len >= min && len <= max
      return mode === 'keep' ? inRange : !inRange
    })
    return result.join('\n')
  }
}
