// @Description: 截取-去首尾空白 - 去除行首/行尾/双侧空白
// @param input 输入文本
// @param config 配置对象 {mode}
// @return 处理后的文本

export default {
  type: 'truncate.trimBlank',
  name: '去首尾空白',
  category: 'truncate',
  icon: '🧹',
  description: '去除行首/行尾/双侧空白',
  defaultConfig: {
    mode: 'both' // leading | trailing | both
  },
  process(input, config) {
    if (!input) return ''
    const mode = config.mode || 'both'
    return input.split('\n').map(line => {
      switch (mode) {
        case 'leading':
          return line.replace(/^\s+/, '')
        case 'trailing':
          return line.replace(/\s+$/, '')
        case 'both':
          return line.trim()
        default:
          return line
      }
    }).join('\n')
  }
}
