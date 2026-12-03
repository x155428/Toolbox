// @Description: 变换-编码转换 - Base64/URL/HTML/Unicode/Hex 互转
// @param input 输入文本
// @param config 配置对象 {from, to}
// @return 处理后的文本

export default {
  type: 'transform.encode',
  name: '编码转换',
  category: 'transform',
  icon: '🔐',
  description: 'Base64/URL/HTML实体/Unicode/Hex 编码转换',
  defaultConfig: {
    from: 'utf8',
    to: 'base64'
  },
  process(input, config) {
    if (!input) return ''
    const { from, to } = config

    // 先解码为 utf8 字符串
    let text = input
    try {
      switch (from) {
        case 'base64':
          text = atob(input)
          break
        case 'url':
          text = decodeURIComponent(input)
          break
        case 'html':
          const div = document.createElement('div')
          div.innerHTML = input
          text = div.textContent || ''
          break
        case 'unicode':
          text = input.replace(/\\u([0-9a-fA-F]{4})/g, (_, h) =>
            String.fromCharCode(parseInt(h, 16)))
          break
        case 'hex':
          text = input.match(/[0-9a-fA-F]{2}/g)?.map(h =>
            String.fromCharCode(parseInt(h, 16))).join('') || ''
          break
      }
    } catch {
      text = input
    }

    // 再编码为目标格式
    switch (to) {
      case 'base64':
        return btoa(unescape(encodeURIComponent(text)))
      case 'url':
        return encodeURIComponent(text)
      case 'html':
        return text.replace(/&/g, '&amp;').replace(/</g, '&lt;')
          .replace(/>/g, '&gt;').replace(/"/g, '&quot;')
      case 'unicode':
        return text.split('').map(c =>
          '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0')).join('')
      case 'hex':
        return Array.from(new TextEncoder().encode(text))
          .map(b => b.toString(16).padStart(2, '0')).join('')
      default:
        return text
    }
  }
}
