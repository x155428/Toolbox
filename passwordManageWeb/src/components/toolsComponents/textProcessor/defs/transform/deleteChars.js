// @Description: 变换-删除字符 - 删除指定字符或字符集范围
// @param input 输入文本
// @param config 配置对象 {chars, useRegex}
// @return 处理后的文本

export default {
  type: 'transform.deleteChars',
  name: '删除字符',
  category: 'transform',
  icon: '✂️',
  description: '删除指定字符或字符集范围',
  defaultConfig: {
    chars: '',
    useRegex: false
  },
  process(input, config) {
    if (!input) return ''
    const { chars, useRegex } = config
    if (!chars) return input

    if (useRegex) {
      try {
        const re = new RegExp(chars, 'g')
        return input.split('\n').map(line => line.replace(re, '')).join('\n')
      } catch {
        return input
      }
    }

    const escaped = chars.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    const re = new RegExp(`[${escaped}]`, 'g')
    return input.split('\n').map(line => line.replace(re, '')).join('\n')
  }
}
