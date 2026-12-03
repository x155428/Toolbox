// @Description: 截取-首尾截取 - 取前N/后N行或字节
// @param input 输入文本
// @param config 配置对象 {mode, count, unit, skip}
// @return 处理后的文本

export default {
  type: 'truncate.headTail',
  name: '首尾截取',
  category: 'truncate',
  icon: '📑',
  description: '取前N/后N行或字节',
  defaultConfig: {
    mode: 'head', // head | tail
    count: 10,
    unit: 'lines', // lines | bytes
    skip: 0
  },
  process(input, config) {
    if (!input) return ''
    const { mode, count, unit, skip } = config
    const n = parseInt(count, 10) || 10
    const skipNum = parseInt(skip, 10) || 0

    if (unit === 'bytes') {
      const bytes = new TextEncoder().encode(input)
      const sliced = mode === 'head' ? bytes.slice(0, n) : bytes.slice(-n)
      return new TextDecoder().decode(sliced)
    }

    let lines = input.split('\n')
    if (skipNum > 0) lines = lines.slice(skipNum)
    return (mode === 'head' ? lines.slice(0, n) : lines.slice(-n)).join('\n')
  }
}
