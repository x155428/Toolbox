// @Description: 变换-大小写转换 - 5种大小写模式
// @param input 输入文本
// @param config 配置对象 {mode}
// @return 处理后的文本

export default {
  type: 'transform.case',
  name: '大小写转换',
  category: 'transform',
  icon: '🔤',
  description: '5种大小写转换模式',
  defaultConfig: {
    mode: 'upper' // upper | lower | capitalize | title | swap
  },
  process(input, config) {
    if (!input) return ''
    const mode = config.mode || 'upper'
    switch (mode) {
      case 'upper':
        return input.toUpperCase()
      case 'lower':
        return input.toLowerCase()
      case 'capitalize':
        return input.replace(/\b\w/g, c => c.toUpperCase())
      case 'title':
        return input.split('\n').map(line =>
          line.replace(/\b\w+/g, word =>
            word.charAt(0).toUpperCase() + word.slice(1).toLowerCase()
          )
        ).join('\n')
      case 'swap':
        return input.split('').map(c =>
          c === c.toUpperCase() ? c.toLowerCase() : c.toUpperCase()
        ).join('')
      default:
        return input
    }
  }
}
