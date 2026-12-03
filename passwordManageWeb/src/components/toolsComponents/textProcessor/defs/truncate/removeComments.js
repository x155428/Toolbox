// @Description: 截取-去注释 - 去除行尾注释
// @param input 输入文本
// @param config 配置对象 {prefix}
// @return 处理后的文本

export default {
  type: 'truncate.removeComments',
  name: '去注释',
  category: 'truncate',
  icon: '🧹',
  description: '去除行尾注释（//、#、-- 等）',
  defaultConfig: {
    prefix: '//'
  },
  process(input, config) {
    if (!input) return ''
    const prefix = config.prefix || '//'
    const escaped = prefix.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    const re = new RegExp(escaped + '.*$')

    return input.split('\n').map(line => {
      // 字符串内的注释符不处理（简化：不处理引号内）
      return line.replace(re, '').replace(/\s+$/, '')
    }).join('\n')
  }
}
