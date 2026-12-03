// @Description: 正则工具函数 - 提供正则匹配高亮、捕获组提取等辅助功能

// @Description: 转义正则特殊字符
// @param str 原字符串
// @return 转义后的字符串
export function escapeRegex(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

// @Description: 正则匹配高亮
// @param text 输入文本
// @param pattern 正则表达式
// @param ignoreCase 是否忽略大小写
// @return {Array} 高亮片段数组 [{text, matched}]
export function highlightMatches(text, pattern, ignoreCase) {
  if (!pattern) return [{ text, matched: false }]
  try {
    const flags = ignoreCase ? 'gi' : 'g'
    const re = new RegExp(pattern, flags)
    const parts = []
    let lastIndex = 0
    let match
    while ((match = re.exec(text)) !== null) {
      if (match.index > lastIndex) {
        parts.push({ text: text.slice(lastIndex, match.index), matched: false })
      }
      parts.push({ text: match[0], matched: true })
      lastIndex = match.index + match[0].length
      if (match.index === re.lastIndex) re.lastIndex++
    }
    if (lastIndex < text.length) {
      parts.push({ text: text.slice(lastIndex), matched: false })
    }
    return parts
  } catch {
    return [{ text, matched: false }]
  }
}

// @Description: 获取正则所有匹配项
// @param text 输入文本
// @param pattern 正则表达式
// @param ignoreCase 是否忽略大小写
// @return {Array} 匹配项数组
export function getAllMatches(text, pattern, ignoreCase) {
  if (!pattern) return []
  try {
    const flags = ignoreCase ? 'gi' : 'g'
    const re = new RegExp(pattern, flags)
    const matches = []
    let match
    while ((match = re.exec(text)) !== null) {
      matches.push({
        full: match[0],
        index: match.index,
        groups: match.slice(1)
      })
      if (match.index === re.lastIndex) re.lastIndex++
    }
    return matches
  } catch {
    return []
  }
}
