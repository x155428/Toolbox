// @Description: 格式化-包裹代码块 - Markdown 代码块包裹
// @param input 输入文本
// @param config 配置对象 {lang}
// @return 处理后的文本

export default {
  type: 'format.wrapBlock',
  name: '包裹代码块',
  category: 'format',
  icon: '📦',
  description: '用 Markdown 代码块包裹文本',
  defaultConfig: {
    lang: ''
  },
  process(input, config) {
    if (!input) return ''
    const lang = config.lang || ''
    const fence = '```'
    return `${fence}${lang}\n${input}\n${fence}`
  }
}
