// @Description: 替换-替换为序号 - 用递增序号替换匹配项
// @param input 输入文本
// @param config 配置对象 {start, step, format}
// @return 处理后的文本

export default {
  type: 'replace.replaceWithIndex',
  name: '替换为序号',
  category: 'replace',
  icon: '🔢',
  description: '将匹配项替换为递增序号',
  defaultConfig: {
    start: 1,
    step: 1,
    format: ''
  },
  process(input, config) {
    if (!input) return ''
    const { start, step, format } = config
    const startNum = parseInt(start, 10) || 1
    const stepNum = parseInt(step, 10) || 1

    let counter = startNum
    const result = input.replace(/\S+/g, (match) => {
      const idx = counter
      counter += stepNum
      return format ? format.replace('{n}', idx) : String(idx)
    })
    return result
  }
}
