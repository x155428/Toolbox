// @Description: 排序-排序 - 字典序/数值/自然数/长度/随机排序
// @param input 输入文本
// @param config 配置对象 {mode, order, ignoreCase}
// @return 处理后的文本

export default {
  type: 'sort.sortLines',
  name: '排序',
  category: 'sort',
  icon: '📶',
  description: '字典序/数值/自然数/长度/随机排序',
  defaultConfig: {
    mode: 'dictionary', // dictionary | numeric | natural | length | random
    order: 'asc', // asc | desc
    ignoreCase: false
  },
  process(input, config) {
    if (!input) return ''
    const { mode, order, ignoreCase } = config
    const lines = input.split('\n')
    const arr = lines.map((line, idx) => ({ line, idx }))

    // 自然数排序键：将连续数字转为数值比较
    const naturalKey = (s) => s.split(/(\d+)/).map(part =>
      isNaN(part) ? part : Number(part))

    const compare = (a, b) => {
      let va = a.line
      let vb = b.line
      if (ignoreCase) { va = va.toLowerCase(); vb = vb.toLowerCase() }

      let result = 0
      switch (mode) {
        case 'numeric': {
          const na = parseFloat(va)
          const nb = parseFloat(vb)
          const aIsNum = !isNaN(na)
          const bIsNum = !isNaN(nb)
          if (aIsNum && bIsNum) result = na - nb
          else if (aIsNum) result = -1
          else if (bIsNum) result = 1
          else result = va.localeCompare(vb)
          break
        }
        case 'natural': {
          const ka = naturalKey(va)
          const kb = naturalKey(vb)
          const len = Math.min(ka.length, kb.length)
          for (let i = 0; i < len; i++) {
            const x = ka[i]
            const y = kb[i]
            if (x !== y) {
              if (typeof x === 'number' && typeof y === 'number') result = x - y
              else result = String(x).localeCompare(String(y))
              break
            }
          }
          if (result === 0) result = ka.length - kb.length
          break
        }
        case 'length':
          result = va.length - vb.length
          break
        case 'random':
          result = Math.random() - 0.5
          break
        default:
          result = va.localeCompare(vb)
      }
      return order === 'asc' ? result : -result
    }

    arr.sort(compare)
    return arr.map(item => item.line).join('\n')
  }
}
