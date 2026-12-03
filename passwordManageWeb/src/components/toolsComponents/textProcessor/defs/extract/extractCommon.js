// @Description: 提取-常见格式 - 提取邮箱/URL/手机号等
// @param input 输入文本
// @param config 配置对象 {type}
// @return 处理后的文本

export default {
  type: 'extract.common',
  name: '提取常见格式',
  category: 'extract',
  icon: '📥',
  description: '提取邮箱/URL/手机号等常见格式',
  defaultConfig: {
    type: 'email' // email | url | phone
  },
  process(input, config) {
    if (!input) return ''
    const patterns = {
      email: /[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}/g,
      url: /https?:\/\/[^\s<>"']+/g,
      phone: /(?:\+?\d{1,3}[-.\s]?)?\(?\d{3}\)?[-.\s]?\d{3}[-.\s]?\d{4}/g
    }
    const pattern = patterns[config.type]
    if (!pattern) return ''

    const matches = input.match(pattern)
    return matches ? matches.join('\n') : ''
  }
}
