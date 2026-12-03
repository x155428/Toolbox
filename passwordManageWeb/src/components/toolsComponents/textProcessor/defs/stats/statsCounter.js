// @Description: 统计-基础统计 - 行数、单词数、字符数、字节数（只读，不改文本）
// @param input 输入文本
// @param config 配置对象 {showLines, showWords, showChars, showBytes}
// @return 统计信息文本

export default {
  type: 'stats.counter',
  name: '基础统计',
  category: 'stats',
  icon: '📊',
  description: '统计行数、单词数、字符数、字节数（只读）',
  defaultConfig: {
    showLines: true,
    showWords: true,
    showChars: true,
    showBytes: false
  },
  process(input, config) {
    if (!input) return ''
    const { showLines, showWords, showChars, showBytes } = config
    const lines = input.split('\n')
    const stats = []

    if (showLines !== false) stats.push(`行数: ${lines.length}`)
    if (showWords !== false) {
      stats.push(`单词: ${input.split(/\s+/).filter(w => w.length > 0).length}`)
    }
    if (showChars !== false) stats.push(`字符: ${input.length}`)
    if (showBytes) {
      stats.push(`字节: ${new TextEncoder().encode(input).length}`)
    }

    return stats.join('  |  ')
  }
}
