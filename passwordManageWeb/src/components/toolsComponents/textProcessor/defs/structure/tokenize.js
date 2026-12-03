// @Description: 结构-分词 - 按空白/标点/正则分词
// @param input 输入文本
// @param config 配置对象 {mode, pattern}
// @return 处理后的文本

export default {
  type: 'structure.tokenize',
  name: '分词',
  category: 'structure',
  icon: '🔤',
  description: '按空白/标点/正则分词，每词一行',
  defaultConfig: {
    mode: 'whitespace', // whitespace | punctuation | regex
    pattern: ''
  },
  process(input, config) {
    if (!input) return ''
    const { mode, pattern } = config
    const tokens = []

    if (mode === 'regex') {
      try {
        const re = new RegExp(pattern, 'g')
        let match
        while ((match = re.exec(input)) !== null) {
          if (match[0]) tokens.push(match[0])
        }
      } catch {
        return input
      }
    } else if (mode === 'punctuation') {
      tokens.push(...input.split(/[\s,;:.!?，；：。！？、\-_/\\|]+/).filter(t => t))
    } else {
      tokens.push(...input.split(/\s+/).filter(t => t))
    }

    return tokens.join('\n')
  }
}
