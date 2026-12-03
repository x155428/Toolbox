// @Description: 替换-文本替换 - 字面量文本替换
// @param input 输入文本
// @param config 配置对象 {find, replace, all, ignoreCase}
// @return 处理后的文本

export default {
  type: 'replace.text',
  name: '文本替换',
  category: 'replace',
  icon: '✏️',
  description: '字面量文本替换，支持全局/逐个',
  defaultConfig: {
    find: '',
    replace: '',
    all: true,
    ignoreCase: false
  },
  process(input, config) {
    if (!input) return ''
    const { find, replace, all, ignoreCase } = config
    if (!find) return input

    const escaped = find.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    const flags = (all ? 'g' : '') + (ignoreCase ? 'i' : '')
    try {
      const re = new RegExp(escaped, flags)
      return input.split('\n').map(line => line.replace(re, replace ?? '')).join('\n')
    } catch {
      return input
    }
  }
}
