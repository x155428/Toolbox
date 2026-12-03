// @Description: 统计-词频统计 - Top N 高频词（只读）
// @param input 输入文本
// @param config 配置对象 {topN}
// @return 词频统计文本

export default {
  type: 'stats.wordFrequency',
  name: '词频统计',
  category: 'stats',
  icon: '📈',
  description: '统计 Top N 高频词（只读）',
  defaultConfig: {
    topN: 10
  },
  process(input, config) {
    if (!input) return ''
    const topN = parseInt(config.topN, 10) || 10
    const words = input.toLowerCase()
      .split(/[^a-z0-9一-龥]+/i)
      .filter(w => w.length > 0)

    const freq = new Map()
    words.forEach(w => freq.set(w, (freq.get(w) || 0) + 1))

    return [...freq.entries()]
      .sort((a, b) => b[1] - a[1])
      .slice(0, topN)
      .map(([word, count]) => `${String(count).padStart(6)}  ${word}`)
      .join('\n')
  }
}
