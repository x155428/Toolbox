// @Description: 变换-反转 - 字符级/单词级/行级反转
// @param input 输入文本
// @param config 配置对象 {level}
// @return 处理后的文本

export default {
  type: 'transform.reverse',
  name: '反转',
  category: 'transform',
  icon: '🔄',
  description: '字符级/单词级/行级反转',
  defaultConfig: {
    level: 'char' // char | word | line
  },
  process(input, config) {
    if (!input) return ''
    const level = config.level || 'char'
    switch (level) {
      case 'char':
        return input.split('').reverse().join('')
      case 'word':
        return input.split('\n').map(line =>
          line.split(/(\s+)/).reverse().join('')).join('\n')
      case 'line':
        return input.split('\n').reverse().join('\n')
      default:
        return input
    }
  }
}
