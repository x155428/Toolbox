// @Description: 变换-压缩重复 - 压缩连续重复字符
// @param input 输入文本
// @param config 配置对象 {chars}
// @return 处理后的文本

export default {
  type: 'transform.squeeze',
  name: '压缩重复',
  category: 'transform',
  icon: '📦',
  description: '压缩连续重复字符',
  defaultConfig: {
    chars: ''
  },
  process(input, config) {
    if (!input) return ''
    const chars = config.chars || ''
    if (!chars) {
      return input.replace(/(.)\1+/g, '$1')
    }
    const escaped = chars.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    const re = new RegExp(`([${escaped}])\\1+`, 'g')
    return input.replace(re, '$1')
  }
}
