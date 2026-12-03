// @Description: 替换-正则替换 - 支持正则和捕获组引用
// @param input 输入文本
// @param config 配置对象 {pattern, replacement, all, multiline}
// @return 处理后的文本

export default {
  type: 'replace.regex',
  name: '正则替换',
  category: 'replace',
  icon: '🔁',
  description: '正则替换，支持捕获组 $1/$2 引用',
  defaultConfig: {
    pattern: '',
    replacement: '',
    all: true,
    multiline: false
  },
  process(input, config) {
    if (!input) return ''
    const { pattern, replacement, all, multiline } = config
    if (!pattern) return input

    let flags = (all ? 'g' : '')
    if (multiline) flags += 'm'

    try {
      const re = new RegExp(pattern, flags)
      // 将 $1/$2 转为 $<1> 以兼容 JS replace 语法
      const rep = (replacement ?? '').replace(/\$(\d+)/g, (_, n) => '$<' + n + '>')
      return input.split('\n').map(line => line.replace(re, rep)).join('\n')
    } catch {
      return input
    }
  }
}
