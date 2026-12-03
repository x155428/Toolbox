// @Description: 格式化-添加内容 - 在行首/行尾/匹配位置前/后插入文本或公式（合并原添加前缀、添加行号）
// @param input 输入文本
// @param config 配置对象 {position, pattern, contentType, content, start, step, pad, format}
// @return 处理后的文本

export default {
  type: 'format.insertContent',
  name: '添加内容',
  category: 'format',
  icon: '✏️',
  description: '在行首/行尾/匹配位置前/后插入文本或公式',
  defaultConfig: {
    position: 'lineStart', // lineStart | lineEnd | beforeMatch | afterMatch
    pattern: '',
    contentType: 'static', // static | increment
    content: '',
    start: 1,
    step: 1,
    pad: 0,
    format: ''
  },
  process(input, config) {
    if (!input) return ''
    const { position, pattern, contentType, content, start, step, pad, format } = config

    const lines = input.split('\n')

    // 生成每行的插入值数组
    const genValues = (lineNum) => {
      if (contentType === 'increment') {
        const startNum = parseInt(start, 10) || 1
        const stepNum = parseInt(step, 10) || 1
        const padNum = parseInt(pad, 10) || 0
        const raw = startNum + (lineNum - 1) * stepNum
        const val = padNum > 0 ? String(raw).padStart(padNum, '0') : String(raw)
        return format ? [format.replace(/\{n\}/g, val)] : [val]
      }
      return content ? [content] : []
    }

    // 根据插入位置生成结果
    if (position === 'lineStart' || position === 'lineEnd') {
      return lines.map((line, i) => {
        const values = genValues(i + 1)
        if (values.length === 0) return line
        const joined = values.join('')
        return position === 'lineStart' ? joined + line : line + joined
      }).join('\n')
    }

    // 匹配位置前/后插入
    if (!pattern) return input
    try {
      const re = new RegExp(pattern, 'g')
      return lines.map((line, i) => {
        const values = genValues(i + 1)
        if (values.length === 0) return line
        const joined = values.join('')
        if (position === 'beforeMatch') {
          return line.replace(re, (m) => joined + m)
        } else {
          return line.replace(re, (m) => m + joined)
        }
      }).join('\n')
    } catch {
      return input
    }
  }
}
