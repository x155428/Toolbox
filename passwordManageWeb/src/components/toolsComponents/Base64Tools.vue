<template>
  <div class="byte-tool">
    <!-- 输入：文本 -> 字节 -->
    <div class="field">
      <div class="field-head">
        <span class="field-title">输入</span>
        <el-select v-model="inputMode" size="small" class="field-select">
          <el-option v-for="item in INPUT_MODES" :key="item.value" :label="item.label" :value="item.value" />
        </el-select>
      </div>
      <textarea v-model="inputText" rows="6" :placeholder="inputPlaceholder"></textarea>
    </div>

    <!-- 结果：字节 -> 文本 -->
    <div class="field">
      <div class="field-head">
        <span class="field-title">
          结果
          <span v-if="result.count" class="field-meta">共 {{ result.count }} 字节</span>
        </span>
        <el-select v-model="outputMode" size="small" class="field-select">
          <el-option v-for="item in OUTPUT_MODES" :key="item.value" :label="item.label" :value="item.value" />
        </el-select>
      </div>
      <textarea :value="result.text" rows="6" readonly placeholder="转换结果会实时显示在这里"></textarea>
      <p v-if="result.error" class="error-text">{{ result.error }}</p>
    </div>

    <div class="actions">
      <el-button size="small" :disabled="!result.text" @click="useResultAsInput">结果作为输入</el-button>
      <el-button size="small" :disabled="!result.text" @click="copyResult">复制结果</el-button>
      <el-button size="small" :disabled="!inputText && !result.text" @click="clear">清空</el-button>
    </div>
  </div>
</template>

<script setup>
  import { computed, ref } from 'vue'
  import { fromByteArray, toByteArray } from 'base64-js'
  import { showError, showSuccess } from '@/js/feedback.js'

  /* 输入格式：决定"文本如何解析成字节" */
  const INPUT_MODES = [
    { value: 'text', label: '文本', placeholder: '输入文本，支持 \\xNN、\\n、\\t、\\0 等转义' },
    { value: 'base64', label: 'Base64', placeholder: '输入 Base64，支持换行、PEM 头尾、URL-safe 字符与省略的填充' },
    { value: 'hex', label: 'Hex / Hex Dump', placeholder: '输入十六进制，支持 0x、\\x 前缀，以及 xxd、hexdump -C 的输出' },
    { value: 'binary', label: '二进制', placeholder: '输入 0/1 串，可用空格分组' },
  ]

  /* 输出格式：决定"字节如何渲染成文本"，input 用于"结果作为输入"时反查输入格式 */
  const OUTPUT_MODES = [
    { value: 'text', label: '文本（UTF-8）', input: 'text' },
    { value: 'latin1', label: '文本（单字节）', input: 'text' },
    { value: 'escaped', label: '文本（\\xNN 转义）', input: 'text' },
    { value: 'base64', label: 'Base64', input: 'base64' },
    { value: 'hex-space', label: 'Hex（空格分隔）', input: 'hex' },
    { value: 'hex', label: 'Hex（连续）', input: 'hex' },
    { value: 'binary', label: '二进制', input: 'binary' },
  ]

  const inputText = ref('')
  const inputMode = ref('base64')
  const outputMode = ref('text')

  /* ---------------- 解析：文本 -> 字节 ---------------- */

  const UTF8_ENCODER = new TextEncoder()
  const UTF8_DECODER = new TextDecoder('utf-8')
  const SIMPLE_ESCAPES = { n: 0x0a, r: 0x0d, t: 0x09, 0: 0x00, '\\': 0x5c }
  const ESCAPE_RE = /\\x[0-9a-fA-F]{2}|\\[nrt0\\]/

  // 文本：无转义时按 UTF-8 编码，含 \xNN / \n / \r / \t / \0 / \\ 时逐字节解析
  function parseText(text) {
    if (!ESCAPE_RE.test(text)) return UTF8_ENCODER.encode(text)

    const bytes = []
    let i = 0
    while (i < text.length) {
      const ch = text[i]
      const next = text[i + 1] || ''
      const hex = next === 'x' || next === 'X' ? text.slice(i + 2, i + 4) : ''

      if (/^[0-9a-fA-F]{2}$/.test(hex)) {
        bytes.push(parseInt(hex, 16))
        i += 4
      } else if (ch === '\\' && SIMPLE_ESCAPES[next] !== undefined) {
        bytes.push(SIMPLE_ESCAPES[next])
        i += 2
      } else {
        const char = String.fromCodePoint(text.codePointAt(i))
        bytes.push(...UTF8_ENCODER.encode(char))
        i += char.length
      }
    }
    return new Uint8Array(bytes)
  }

  // Base64：容忍空白、PEM 头尾、URL-safe 字符与省略的填充
  function parseBase64(text) {
    let value = text
      .replace(/-----(BEGIN|END)[^-]*-----/gi, '')
      .replace(/\s+/g, '')
      .replace(/-/g, '+')
      .replace(/_/g, '/')

    if (!value) throw new Error('没有可解析的 Base64 内容')

    const invalid = value.match(/[^A-Za-z0-9+/=]/)
    if (invalid) throw new Error(`包含非法字符「${invalid[0]}」`)
    if (/=[^=]/.test(value)) throw new Error('填充符「=」只能出现在末尾')

    value = value.replace(/=+$/, '')
    if (!value) throw new Error('没有可解析的 Base64 内容')
    if (value.length % 4 === 1) throw new Error('Base64 长度非法（可能是数据被截断）')

    try {
      return toByteArray(value + '='.repeat((4 - (value.length % 4)) % 4))
    } catch (error) {
      throw new Error('Base64 解码失败，请检查内容是否完整')
    }
  }

  // 十六进制：支持 xxd / hexdump -C / 0x / \xNN / 空格与逗号分隔
  function parseHex(text) {
    const bytes = []
    for (const rawLine of text.split(/\r?\n/)) {
      const tokens = stripDumpColumns(rawLine).match(/[0-9a-fA-F]+/g) || []
      for (const token of tokens) {
        if (token.length % 2 !== 0) throw new Error(`十六进制片段「${token}」长度为奇数`)
        for (let i = 0; i < token.length; i += 2) {
          bytes.push(parseInt(token.slice(i, i + 2), 16))
        }
      }
    }
    if (!bytes.length) throw new Error('没有解析出十六进制字节')
    return new Uint8Array(bytes)
  }

  // 去掉 hex dump 的 ASCII 列与偏移列。偏移列必须跟「:」或两个以上空格，
  // 否则形如 "8950 4e47" 的纯 hex 数据首字节会被当成偏移误删
  function stripDumpColumns(line) {
    const asciiIndex = line.indexOf('|')
    const isDump = asciiIndex !== -1
    let value = isDump ? line.slice(0, asciiIndex) : line

    value = value.replace(/0x/gi, ' ').replace(/\\x/gi, ' ')
    value = value.replace(/^\s*[0-9a-fA-F]{4,16}:\s*/, ' ')
    return isDump ? value.replace(/^\s*[0-9a-fA-F]{4,16}\s{2,}/, ' ') : value
  }

  function parseBinary(text) {
    const bits = text.replace(/\s+/g, '')
    if (!bits) throw new Error('没有可解析的二进制内容')
    if (/[^01]/.test(bits)) throw new Error('二进制内容只能包含 0 和 1')
    if (bits.length % 8 !== 0) throw new Error('二进制位长度必须是 8 的倍数')

    const bytes = new Uint8Array(bits.length / 8)
    for (let i = 0; i < bytes.length; i++) {
      bytes[i] = parseInt(bits.slice(i * 8, i * 8 + 8), 2)
    }
    return bytes
  }

  /* ---------------- 渲染：字节 -> 文本 ---------------- */

  const hexString = (bytes, separator) =>
    Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join(separator)

  function formatLatin1(bytes) {
    let text = ''
    for (let i = 0; i < bytes.length; i += 8192) {
      text += String.fromCharCode(...bytes.subarray(i, i + 8192))
    }
    return text
  }

  const ESCAPE_NAMES = { 0x0a: '\\n', 0x0d: '\\r', 0x09: '\\t', 0x5c: '\\\\' }

  function formatEscaped(bytes) {
    let text = ''
    for (const byte of bytes) {
      if (ESCAPE_NAMES[byte]) text += ESCAPE_NAMES[byte]
      else if (byte >= 0x20 && byte <= 0x7e) text += String.fromCharCode(byte)
      else text += `\\x${byte.toString(16).padStart(2, '0')}`
    }
    return text
  }

  const PARSERS = {
    text: parseText,
    base64: parseBase64,
    hex: parseHex,
    binary: parseBinary,
  }

  const RENDERERS = {
    text: (bytes) => UTF8_DECODER.decode(bytes),
    latin1: formatLatin1,
    escaped: formatEscaped,
    base64: (bytes) => (bytes.length ? fromByteArray(bytes) : ''),
    'hex-space': (bytes) => hexString(bytes, ' '),
    hex: (bytes) => hexString(bytes, ''),
    binary: (bytes) => Array.from(bytes, (byte) => byte.toString(2).padStart(8, '0')).join(' '),
  }

  /* ---------------- 状态 ---------------- */

  const result = computed(() => {
    if (!inputText.value.trim()) return { text: '', count: 0, error: '' }

    try {
      const bytes = PARSERS[inputMode.value](inputText.value)
      return { text: RENDERERS[outputMode.value](bytes), count: bytes.length, error: '' }
    } catch (error) {
      return { text: '', count: 0, error: error.message }
    }
  })

  const inputPlaceholder = computed(
    () => INPUT_MODES.find((item) => item.value === inputMode.value)?.placeholder || ''
  )

  const useResultAsInput = () => {
    const mode = OUTPUT_MODES.find((item) => item.value === outputMode.value)
    inputText.value = result.value.text
    inputMode.value = mode?.input || 'text'
  }

  const copyResult = async () => {
    try {
      await navigator.clipboard.writeText(result.value.text)
      showSuccess('结果已复制到剪贴板')
    } catch (error) {
      showError('复制失败，请手动选择结果复制')
    }
  }

  const clear = () => {
    inputText.value = ''
  }
</script>

<style scoped>
  .byte-tool {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .field-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .field-title {
    display: flex;
    align-items: baseline;
    gap: 8px;
    font-size: 13px;
    font-weight: var(--font-weight-bold);
    color: var(--text-main);
  }

  .field-meta {
    font-size: 12px;
    font-weight: normal;
    color: var(--text-muted);
  }

  .field-select {
    width: 190px;
  }

  textarea {
    width: 100%;
    min-height: 120px;
    padding: 10px 12px;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 13px;
    line-height: 1.6;
    color: var(--text-main);
    background: var(--bg-container);
    border: 1px solid var(--border-color);
    border-radius: var(--radius-md);
    resize: vertical;
  }

  textarea:focus {
    outline: none;
    border-color: var(--color-primary);
    box-shadow: 0 0 0 2px var(--color-primary-light);
  }

  .error-text {
    margin: 0;
    font-size: 12px;
    color: var(--color-danger);
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .actions :deep(.el-button + .el-button) {
    margin-left: 0;
  }
</style>
