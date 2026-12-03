<template>
  <div class="encoding-conversion">
    <div class="tab-nav">
      <button :class="['tab-btn', { active: activeTab === 'base' }]" @click="activeTab = 'base'">进制转换</button>
      <button :class="['tab-btn', { active: activeTab === 'encoding' }]" @click="activeTab = 'encoding'">字符编码</button>
    </div>

    <div v-if="activeTab === 'base'" class="panel">
      <div class="form-row">
        <div class="form-group flex-1">
          <label>输入数值</label>
          <input v-model="baseInput" @input="convertBase" placeholder="请输入要转换的数值..." class="input" />
        </div>
      </div>
      <div class="form-row">
        <div class="form-group">
          <label>源进制</label>
          <select v-model="fromBase" @change="convertBase" class="select">
            <option v-for="b in baseOptions" :key="b.value" :value="b.value">{{ b.label }}</option>
          </select>
        </div>
        <div class="arrow">→</div>
        <div class="form-group">
          <label>目标进制</label>
          <select v-model="toBase" @change="convertBase" class="select">
            <option v-for="b in baseOptions" :key="b.value" :value="b.value">{{ b.label }}</option>
          </select>
        </div>
      </div>

      <div v-if="baseError" class="error">{{ baseError }}</div>

      <div v-if="baseResult" class="result-block">
        <div class="result-header">
          <span>{{ getBaseLabel(toBase) }}</span>
          <button @click="copy(baseResult)" class="btn-copy">复制</button>
        </div>
        <div class="result-value">{{ baseResult }}</div>
      </div>

      <div v-if="baseInput && !baseError" class="all-bases">
        <h4>所有进制表示</h4>
        <div class="bases-grid">
          <div v-for="b in baseOptions" :key="b.value" class="base-card">
            <span class="base-card-label">{{ b.label }}</span>
            <span class="base-card-value">{{ doConvertBase(baseInput, fromBase, b.value) }}</span>
            <button @click="copy(doConvertBase(baseInput, fromBase, b.value))" class="btn-copy-sm">复制</button>
          </div>
        </div>
      </div>
    </div>

    <div v-if="activeTab === 'encoding'" class="panel">
      <div class="form-row">
        <div class="form-group flex-1">
          <label>输入文本</label>
          <textarea v-model="encInput" @input="convertEncoding" placeholder="输入文本或十六进制编码（空格分隔）..." class="textarea"
            rows="4"></textarea>
        </div>
      </div>
      <div class="form-row">
        <div class="form-group">
          <label>转换模式</label>
          <select v-model="encMode" @change="convertEncoding" class="select">
            <option value="textToHex">文本 → 十六进制</option>
            <option value="hexToText">十六进制 → 文本</option>
            <option value="textToBin">文本 → 二进制</option>
            <option value="binToText">二进制 → 文本</option>
            <option value="textToDec">文本 → 十进制</option>
            <option value="decToText">十进制 → 文本</option>
            <option value="textToOct">文本 → 八进制</option>
            <option value="octToText">八进制 → 文本</option>
          </select>
        </div>
        <div class="form-group">
          <label>字符编码</label>
          <select v-model="charEncoding" @change="convertEncoding" class="select">
            <option value="utf-8">UTF-8</option>
            <option value="utf-16le">UTF-16 LE</option>
            <option value="utf-16be">UTF-16 BE</option>
            <option value="gbk">GBK</option>
            <option value="ascii">ASCII</option>
          </select>
        </div>
      </div>

      <div v-if="encError" class="error">{{ encError }}</div>

      <div v-if="encResult" class="result-block">
        <div class="result-header">
          <span>转换结果</span>
          <button @click="copy(encResult)" class="btn-copy">复制</button>
        </div>
        <div class="result-value pre-wrap">{{ encResult }}</div>
      </div>

      <div v-if="encInput && !encError" class="char-info">
        <h4>字符详情</h4>
        <div class="char-grid">
          <div v-for="(item, idx) in charDetails" :key="idx" class="char-card">
            <div class="char-display">{{ item.char }}</div>
            <div class="char-codes">
              <span>Unicode: {{ item.unicode }}</span>
              <span>UTF-8: {{ item.utf8 }}</span>
              <span>十进制: {{ item.dec }}</span>
            </div>
          </div>
        </div>
      </div>
    </div>

    <div v-if="toastMsg" class="toast">{{ toastMsg }}</div>
  </div>
</template>

<script setup>
  import { ref } from 'vue'

  const activeTab = ref('base')
  const toastMsg = ref('')

  const baseInput = ref('')
  const fromBase = ref('10')
  const toBase = ref('16')
  const baseResult = ref('')
  const baseError = ref('')

  const encInput = ref('')
  const encMode = ref('textToHex')
  const charEncoding = ref('utf-8')
  const encResult = ref('')
  const encError = ref('')
  const charDetails = ref([])

  const baseOptions = [
    { value: '2', label: '二进制 (Binary)' },
    { value: '8', label: '八进制 (Octal)' },
    { value: '10', label: '十进制 (Decimal)' },
    { value: '16', label: '十六进制 (Hex)' },
    { value: '32', label: '32进制' },
    { value: '36', label: '36进制' }
  ]

  const getBaseLabel = (base) => {
    const found = baseOptions.find(b => b.value === base)
    return found ? found.label : `${base}进制`
  }

  const doConvertBase = (value, from, to) => {
    try {
      if (!value || !value.trim()) return ''
      let clean = value.trim()
      if (from === '2' && clean.startsWith('0b')) clean = clean.slice(2)
      if (from === '8' && clean.startsWith('0o')) clean = clean.slice(2)
      if (from === '16' && clean.startsWith('0x')) clean = clean.slice(2)

      const radix = parseInt(from)
      const validChars = '0123456789abcdefghijklmnopqrstuvwxyz'.slice(0, radix)
      if (!clean.toLowerCase().split('').every(c => validChars.includes(c))) {
        return '无效输入'
      }

      const decimal = parseInt(clean, radix)
      if (isNaN(decimal)) return '转换失败'

      let result = decimal.toString(parseInt(to)).toUpperCase()
      if (to === '2') result = '0b' + result
      if (to === '8') result = '0o' + result
      if (to === '16') result = '0x' + result
      return result
    } catch {
      return '转换错误'
    }
  }

  const convertBase = () => {
    baseError.value = ''
    baseResult.value = ''
    if (!baseInput.value.trim()) return

    const result = doConvertBase(baseInput.value, fromBase.value, toBase.value)
    if (result.includes('无效') || result.includes('失败') || result.includes('错误')) {
      baseError.value = result
    } else {
      baseResult.value = result
    }
  }

  const textToBytes = (text, encoding) => {
    if (encoding === 'utf-8') {
      return new TextEncoder().encode(text)
    }
    if (encoding === 'utf-16le') {
      const bytes = new Uint8Array(text.length * 2)
      for (let i = 0; i < text.length; i++) {
        const code = text.charCodeAt(i)
        bytes[i * 2] = code & 0xff
        bytes[i * 2 + 1] = (code >> 8) & 0xff
      }
      return bytes
    }
    if (encoding === 'utf-16be') {
      const bytes = new Uint8Array(text.length * 2)
      for (let i = 0; i < text.length; i++) {
        const code = text.charCodeAt(i)
        bytes[i * 2] = (code >> 8) & 0xff
        bytes[i * 2 + 1] = code & 0xff
      }
      return bytes
    }
    if (encoding === 'ascii') {
      const bytes = new Uint8Array(text.length)
      for (let i = 0; i < text.length; i++) {
        bytes[i] = text.charCodeAt(i) & 0x7f
      }
      return bytes
    }
    if (encoding === 'gbk') {
      return new TextEncoder().encode(text)
    }
    return new TextEncoder().encode(text)
  }

  const bytesToText = (bytes, encoding) => {
    if (encoding === 'utf-8') {
      return new TextDecoder('utf-8').decode(bytes)
    }
    if (encoding === 'utf-16le') {
      let result = ''
      for (let i = 0; i < bytes.length; i += 2) {
        const low = bytes[i] || 0
        const high = bytes[i + 1] || 0
        result += String.fromCharCode(high << 8 | low)
      }
      return result
    }
    if (encoding === 'utf-16be') {
      let result = ''
      for (let i = 0; i < bytes.length; i += 2) {
        const high = bytes[i] || 0
        const low = bytes[i + 1] || 0
        result += String.fromCharCode(high << 8 | low)
      }
      return result
    }
    if (encoding === 'ascii') {
      let result = ''
      for (let i = 0; i < bytes.length; i++) {
        result += String.fromCharCode(bytes[i] & 0x7f)
      }
      return result
    }
    if (encoding === 'gbk') {
      return new TextDecoder('utf-8').decode(bytes)
    }
    return new TextDecoder('utf-8').decode(bytes)
  }

  const hexToBytes = (hex) => {
    const cleaned = hex.replace(/\s+/g, '').replace(/0x/gi, '')
    if (cleaned.length % 2 !== 0) throw new Error('十六进制长度必须为偶数')
    const bytes = new Uint8Array(cleaned.length / 2)
    for (let i = 0; i < cleaned.length; i += 2) {
      const byte = parseInt(cleaned.substr(i, 2), 16)
      if (isNaN(byte)) throw new Error('无效的十六进制数据')
      bytes[i / 2] = byte
    }
    return bytes
  }

  const bytesToHex = (bytes) => {
    return Array.from(bytes).map(b => b.toString(16).padStart(2, '0').toUpperCase()).join(' ')
  }

  const binToBytes = (bin) => {
    const cleaned = bin.replace(/\s+/g, '')
    if (cleaned.length % 8 !== 0) throw new Error('二进制长度必须为8的倍数')
    const bytes = new Uint8Array(cleaned.length / 8)
    for (let i = 0; i < cleaned.length; i += 8) {
      const byte = parseInt(cleaned.substr(i, 8), 2)
      if (isNaN(byte)) throw new Error('无效的二进制数据')
      bytes[i / 8] = byte
    }
    return bytes
  }

  const bytesToBin = (bytes) => {
    return Array.from(bytes).map(b => b.toString(2).padStart(8, '0')).join(' ')
  }

  const decToBytes = (dec) => {
    const parts = dec.trim().split(/\s+/)
    const bytes = new Uint8Array(parts.length)
    for (let i = 0; i < parts.length; i++) {
      const val = parseInt(parts[i], 10)
      if (isNaN(val) || val < 0 || val > 255) throw new Error('无效的十进制数据（需0-255）')
      bytes[i] = val
    }
    return bytes
  }

  const bytesToDec = (bytes) => {
    return Array.from(bytes).map(b => b.toString(10)).join(' ')
  }

  const octToBytes = (oct) => {
    const parts = oct.trim().split(/\s+/)
    const bytes = new Uint8Array(parts.length)
    for (let i = 0; i < parts.length; i++) {
      const val = parseInt(parts[i], 8)
      if (isNaN(val) || val < 0 || val > 255) throw new Error('无效的八进制数据（需0-377）')
      bytes[i] = val
    }
    return bytes
  }

  const bytesToOct = (bytes) => {
    return Array.from(bytes).map(b => b.toString(8).padStart(3, '0')).join(' ')
  }

  const convertEncoding = () => {
    encError.value = ''
    encResult.value = ''
    charDetails.value = []

    if (!encInput.value.trim()) return

    try {
      const mode = encMode.value
      const enc = charEncoding.value

      if (mode === 'textToHex') {
        const bytes = textToBytes(encInput.value, enc)
        encResult.value = bytesToHex(bytes)
        buildCharDetails(encInput.value)
      } else if (mode === 'hexToText') {
        const bytes = hexToBytes(encInput.value)
        encResult.value = bytesToText(bytes, enc)
      } else if (mode === 'textToBin') {
        const bytes = textToBytes(encInput.value, enc)
        encResult.value = bytesToBin(bytes)
        buildCharDetails(encInput.value)
      } else if (mode === 'binToText') {
        const bytes = binToBytes(encInput.value)
        encResult.value = bytesToText(bytes, enc)
      } else if (mode === 'textToDec') {
        const bytes = textToBytes(encInput.value, enc)
        encResult.value = bytesToDec(bytes)
        buildCharDetails(encInput.value)
      } else if (mode === 'decToText') {
        const bytes = decToBytes(encInput.value)
        encResult.value = bytesToText(bytes, enc)
      } else if (mode === 'textToOct') {
        const bytes = textToBytes(encInput.value, enc)
        encResult.value = bytesToOct(bytes)
        buildCharDetails(encInput.value)
      } else if (mode === 'octToText') {
        const bytes = octToBytes(encInput.value)
        encResult.value = bytesToText(bytes, enc)
      }
    } catch (e) {
      encError.value = e.message || '转换失败'
    }
  }

  const buildCharDetails = (text) => {
    charDetails.value = []
    for (let i = 0; i < text.length && i < 50; i++) {
      const code = text.charCodeAt(i)
      const utf8Bytes = new TextEncoder().encode(text[i])
      charDetails.value.push({
        char: text[i] === ' ' ? '␣' : text[i],
        unicode: 'U+' + code.toString(16).toUpperCase().padStart(4, '0'),
        utf8: Array.from(utf8Bytes).map(b => b.toString(16).padStart(2, '0').toUpperCase()).join(' '),
        dec: code
      })
    }
  }

  const copy = async (text) => {
    try {
      await navigator.clipboard.writeText(text)
      toastMsg.value = '已复制'
      setTimeout(() => { toastMsg.value = '' }, 1500)
    } catch {
      const ta = document.createElement('textarea')
      ta.value = text
      ta.style.position = 'fixed'
      ta.style.left = '-9999px'
      document.body.appendChild(ta)
      ta.select()
      document.execCommand('copy')
      document.body.removeChild(ta)
      toastMsg.value = '已复制'
      setTimeout(() => { toastMsg.value = '' }, 1500)
    }
  }
</script>

<style scoped>
  .encoding-conversion {
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .tab-nav {
    display: flex;
    gap: 2px;
    background: var(--bg-muted);
    border-radius: var(--radius-lg);
    padding: 3px;
    margin-bottom: var(--space-md);
  }

  .tab-btn {
    flex: 1;
    padding: 10px 20px;
    border: none;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    font-size: var(--font-size-base);
    font-weight: var(--font-weight-medium);
    border-radius: var(--radius-md);
    transition: all var(--transition-base);
    position: relative;
  }

  .tab-btn:hover {
    color: var(--text-main);
    background: var(--bg-hover);
  }

  .tab-btn.active {
    color: var(--color-primary);
    background: var(--bg-container);
    box-shadow: var(--shadow-sm);
    font-weight: var(--font-weight-bold);
  }

  .panel {
    flex: 1;
    overflow-y: auto;
    padding: 0 2px;
  }

  .form-row {
    display: flex;
    gap: var(--space-md);
    align-items: flex-end;
    margin-bottom: var(--space-md);
  }

  .form-group {
    display: flex;
    flex-direction: column;
    gap: var(--space-xs);
  }

  .form-group label {
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    color: var(--text-secondary);
    letter-spacing: 0.3px;
  }

  .flex-1 {
    flex: 1;
  }

  .input,
  .textarea,
  .select {
    padding: 10px 14px;
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    background: var(--bg-container);
    color: var(--text-main);
    font-size: var(--font-size-base);
    transition: all var(--transition-base);
  }

  .input:hover,
  .textarea:hover,
  .select:hover {
    border-color: var(--border-color-strong, var(--border-color));
  }

  .input:focus,
  .textarea:focus,
  .select:focus {
    outline: none;
    border-color: var(--color-primary);
    box-shadow: 0 0 0 3px var(--color-primary-light);
  }

  .textarea {
    resize: vertical;
    min-height: 90px;
    font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
    line-height: 1.6;
  }

  .arrow {
    font-size: 22px;
    color: var(--color-primary);
    font-weight: bold;
    padding: 0 var(--space-sm);
    align-self: center;
    margin-bottom: 6px;
    animation: pulse 2s ease-in-out infinite;
  }

  @keyframes pulse {

    0%,
    100% {
      opacity: 1;
    }

    50% {
      opacity: 0.5;
    }
  }

  .error {
    padding: 12px 16px;
    background: rgba(248, 113, 113, 0.08);
    border: 1px solid var(--color-danger);
    border-left: 3px solid var(--color-danger);
    border-radius: var(--radius-md);
    color: var(--color-danger);
    font-size: var(--font-size-sm);
    margin-bottom: var(--space-md);
    animation: shake 0.3s ease;
  }

  @keyframes shake {

    0%,
    100% {
      transform: translateX(0);
    }

    25% {
      transform: translateX(-4px);
    }

    75% {
      transform: translateX(4px);
    }
  }

  .result-block {
    background: var(--bg-container);
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-lg);
    margin-bottom: var(--space-md);
    overflow: hidden;
    box-shadow: var(--shadow-sm);
    transition: box-shadow var(--transition-base);
  }

  .result-block:hover {
    box-shadow: var(--shadow-md);
  }

  .result-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 10px 16px;
    background: linear-gradient(135deg, var(--color-primary-light), var(--bg-hover));
    border-bottom: 1px solid var(--border-color-light);
    font-weight: var(--font-weight-bold);
    font-size: var(--font-size-sm);
    color: var(--color-primary);
    text-transform: uppercase;
    letter-spacing: 0.5px;
  }

  .result-value {
    padding: 16px;
    font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
    font-size: var(--font-size-base);
    color: var(--text-main);
    word-break: break-all;
    line-height: 1.6;
    background: var(--bg-container);
  }

  .pre-wrap {
    white-space: pre-wrap;
  }

  .btn-copy,
  .btn-copy-sm {
    padding: 5px 14px;
    background: var(--color-primary);
    color: var(--text-inverse);
    border: none;
    border-radius: var(--radius-sm);
    cursor: pointer;
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    transition: all var(--transition-base);
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .btn-copy:hover,
  .btn-copy-sm:hover {
    background: var(--color-primary-hover);
    transform: translateY(-1px);
    box-shadow: var(--shadow-sm);
  }

  .btn-copy:active,
  .btn-copy-sm:active {
    transform: translateY(0);
  }

  .btn-copy-sm {
    padding: 3px 10px;
    font-size: 11px;
  }

  .all-bases h4,
  .char-info h4 {
    margin: 0 0 var(--space-sm) 0;
    font-size: var(--font-size-base);
    font-weight: var(--font-weight-bold);
    color: var(--text-main);
    padding-bottom: var(--space-xs);
    border-bottom: 2px solid var(--color-primary-light);
    display: inline-block;
  }

  .bases-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: var(--space-sm);
  }

  .base-card {
    display: flex;
    align-items: center;
    gap: var(--space-sm);
    padding: 10px 14px;
    background: var(--bg-container);
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    transition: all var(--transition-base);
  }

  .base-card:hover {
    border-color: var(--color-primary);
    box-shadow: var(--shadow-sm);
    transform: translateY(-1px);
  }

  .base-card-label {
    font-weight: var(--font-weight-bold);
    font-size: var(--font-size-sm);
    color: var(--color-primary);
    min-width: 100px;
    padding: 2px 8px;
    background: var(--color-primary-light);
    border-radius: var(--radius-sm);
    text-align: center;
  }

  .base-card-value {
    flex: 1;
    font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
    font-size: var(--font-size-sm);
    color: var(--text-main);
    word-break: break-all;
  }

  .char-info {
    margin-top: var(--space-md);
  }

  .char-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
    gap: var(--space-sm);
  }

  .char-card {
    padding: 12px;
    background: var(--bg-container);
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    transition: all var(--transition-base);
    text-align: center;
  }

  .char-card:hover {
    border-color: var(--color-primary);
    box-shadow: var(--shadow-sm);
    transform: translateY(-2px);
  }

  .char-display {
    font-size: 32px;
    font-weight: bold;
    color: var(--color-primary);
    margin-bottom: 8px;
    line-height: 1.2;
    text-shadow: 0 2px 4px rgba(96, 165, 250, 0.15);
  }

  .char-codes {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 11px;
    color: var(--text-secondary);
    font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
  }

  .toast {
    position: fixed;
    top: 20px;
    right: 20px;
    padding: 10px 20px;
    background: var(--color-success);
    color: var(--text-inverse);
    border-radius: var(--radius-md);
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    z-index: 1000;
    box-shadow: var(--shadow-md);
    animation: toastIn 0.3s cubic-bezier(0.34, 1.56, 0.64, 1);
  }

  @keyframes toastIn {
    from {
      transform: translateX(100%) scale(0.8);
      opacity: 0;
    }

    to {
      transform: translateX(0) scale(1);
      opacity: 1;
    }
  }
</style>