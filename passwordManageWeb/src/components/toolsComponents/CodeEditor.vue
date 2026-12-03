<template>
  <div class="code-editor" :class="{ 'is-readonly': readonly }">
    <div class="editor-toolbar" v-if="showToolbar">
      <div class="toolbar-left">
        <span class="lang-badge">{{ languageLabel }}</span>
        <span class="cursor-pos" v-if="cursorInfo">{{ cursorInfo }}</span>
        <slot name="toolbar-left"></slot>
      </div>
      <div class="toolbar-right">
        <slot name="toolbar-right"></slot>
        <button v-if="!readonly" @click="formatCode" class="toolbar-btn" title="格式化 (Ctrl+Shift+F)">格式化</button>
        <button v-if="!readonly" @click="compressCode" class="toolbar-btn" title="压缩">压缩</button>
        <button @click="toggleWrap" class="toolbar-btn" :class="{ active: lineWrapping }" title="自动换行">换行</button>
        <button @click="copyAll" class="toolbar-btn" title="复制全部">复制</button>
      </div>
    </div>
    <div ref="editorRef" class="editor-container"></div>
    <div v-if="errorMsg" class="editor-error">{{ errorMsg }}</div>
  </div>
</template>

<script setup>
import { ref, onMounted, onUnmounted, watch, computed, nextTick } from 'vue'
import CodeMirror from 'codemirror'
import 'codemirror/lib/codemirror.css'
import 'codemirror/mode/javascript/javascript.js'
import 'codemirror/mode/xml/xml.js'
import 'codemirror/addon/edit/matchbrackets.js'
import 'codemirror/addon/edit/closebrackets.js'
import 'codemirror/addon/edit/closetag.js'
import 'codemirror/addon/fold/foldcode.js'
import 'codemirror/addon/fold/foldgutter.js'
import 'codemirror/addon/fold/foldgutter.css'
import 'codemirror/addon/fold/brace-fold.js'
import 'codemirror/addon/fold/xml-fold.js'
import 'codemirror/addon/fold/comment-fold.js'
import 'codemirror/addon/selection/active-line.js'
import 'codemirror/addon/search/searchcursor.js'
import 'codemirror/addon/search/search.js'
import 'codemirror/addon/dialog/dialog.js'
import 'codemirror/addon/dialog/dialog.css'
import 'codemirror/addon/display/autorefresh.js'

const props = defineProps({
  modelValue: { type: String, default: '' },
  language: { type: String, default: 'json', validator: v => ['json', 'xml', 'text'].includes(v) },
  readonly: { type: Boolean, default: false },
  showToolbar: { type: Boolean, default: true },
  lineWrapping: { type: Boolean, default: false },
  height: { type: String, default: '100%' }
})

const emit = defineEmits(['update:modelValue', 'change', 'validate'])

const editorRef = ref(null)
const errorMsg = ref('')
const cursorInfo = ref('')
const wrapEnabled = ref(props.lineWrapping)
let editor = null
let isExternalUpdate = false

const languageLabel = computed(() => {
  const map = { json: 'JSON', xml: 'XML', text: 'Text' }
  return map[props.language] || props.language
})

const modeMap = {
  json: { name: 'application/json', json: true },
  xml: { name: 'application/xml' },
  text: { name: 'text/plain' }
}

const formatCode = () => {
  if (!editor) return
  const value = editor.getValue()
  if (!value.trim()) return

  if (props.language === 'json') {
    try {
      const parsed = JSON.parse(value)
      const formatted = JSON.stringify(parsed, null, 2)
      editor.setValue(formatted)
      errorMsg.value = ''
      emit('validate', { valid: true })
    } catch (e) {
      errorMsg.value = 'JSON 格式错误: ' + e.message
      emit('validate', { valid: false, error: e.message })
    }
  } else if (props.language === 'xml') {
    try {
      const parser = new DOMParser()
      const doc = parser.parseFromString(value, 'application/xml')
      const parseError = doc.querySelector('parsererror')
      if (parseError) {
        errorMsg.value = 'XML 格式错误: ' + parseError.textContent.substring(0, 150)
        emit('validate', { valid: false, error: errorMsg.value })
        return
      }
      const formatted = serializeXml(doc)
      editor.setValue(formatted)
      errorMsg.value = ''
      emit('validate', { valid: true })
    } catch (e) {
      errorMsg.value = 'XML 格式错误: ' + e.message
      emit('validate', { valid: false, error: e.message })
    }
  }
}

const compressCode = () => {
  if (!editor) return
  const value = editor.getValue()
  if (!value.trim()) return

  if (props.language === 'json') {
    try {
      const parsed = JSON.parse(value)
      editor.setValue(JSON.stringify(parsed))
      errorMsg.value = ''
    } catch (e) {
      errorMsg.value = 'JSON 格式错误: ' + e.message
    }
  } else if (props.language === 'xml') {
    try {
      const parser = new DOMParser()
      const doc = parser.parseFromString(value, 'application/xml')
      if (!doc.querySelector('parsererror')) {
        editor.setValue(new XMLSerializer().serializeToString(doc))
      } else {
        editor.setValue(value.replace(/>\s+</g, '><').replace(/\n/g, '').replace(/\s{2,}/g, ' ').trim())
      }
      errorMsg.value = ''
    } catch {
      editor.setValue(value.replace(/>\s+</g, '><').replace(/\n/g, '').replace(/\s{2,}/g, ' ').trim())
    }
  }
}

const serializeXml = (doc) => {
  let result = ''
  for (let i = 0; i < doc.childNodes.length; i++) {
    const node = doc.childNodes[i]
    if (node.nodeType === 7) {
      result += '<?' + node.target + (node.data ? ' ' + node.data : '') + '?>\n'
    } else if (node.nodeType === 10) {
      result += '<!DOCTYPE ' + node.name
      if (node.publicId) result += ' PUBLIC "' + node.publicId + '"'
      if (node.systemId) result += ' "' + node.systemId + '"'
      result += '>\n'
    } else {
      result += serializeNode(node, 0)
    }
  }
  return result.trim()
}

const serializeNode = (node, indent) => {
  const pad = '  '
  const level = pad.repeat(indent)

  if (node.nodeType === 3) {
    const text = node.textContent.trim()
    if (!text) return ''
    return level + text + '\n'
  }
  if (node.nodeType === 4) return level + '<![CDATA[' + node.textContent + ']]>\n'
  if (node.nodeType === 8) return level + '<!--' + node.textContent + '-->\n'
  if (node.nodeType === 10) return ''
  if (node.nodeType !== 1) return ''

  const tag = node.tagName
  let attrs = ''
  if (node.attributes) {
    for (let i = 0; i < node.attributes.length; i++) {
      const a = node.attributes[i]
      attrs += ' ' + a.name + '="' + a.value + '"'
    }
  }

  const children = node.childNodes
  if (children.length === 0) return level + '<' + tag + attrs + '/>\n'

  let hasOnlyText = true
  for (let i = 0; i < children.length; i++) {
    if (children[i].nodeType === 1) { hasOnlyText = false; break }
  }

  if (hasOnlyText) {
    let text = ''
    for (let i = 0; i < children.length; i++) text += children[i].textContent
    return level + '<' + tag + attrs + '>' + text.trim() + '</' + tag + '>\n'
  }

  let inner = ''
  for (let i = 0; i < children.length; i++) inner += serializeNode(children[i], indent + 1)
  return level + '<' + tag + attrs + '>\n' + inner + level + '</' + tag + '>\n'
}

const toggleWrap = () => {
  wrapEnabled.value = !wrapEnabled.value
  if (editor) editor.setOption('lineWrapping', wrapEnabled.value)
}

const copyAll = async () => {
  if (!editor) return
  const text = editor.getValue()
  try {
    await navigator.clipboard.writeText(text)
  } catch {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.left = '-9999px'
    document.body.appendChild(ta)
    ta.select()
    document.execCommand('copy')
    document.body.removeChild(ta)
  }
}

const validate = () => {
  if (!editor) return
  const value = editor.getValue()
  errorMsg.value = ''

  if (!value.trim()) {
    emit('validate', { valid: false, error: '' })
    return
  }

  if (props.language === 'json') {
    try {
      JSON.parse(value)
      emit('validate', { valid: true })
    } catch (e) {
      let msg = e.message
      const match = msg.match(/position (\d+)/)
      if (match) {
        const pos = parseInt(match[1])
        const lines = value.substring(0, pos).split('\n')
        msg = `第${lines.length}行, 第${lines[lines.length - 1].length + 1}列: ${msg}`
      }
      errorMsg.value = msg
      emit('validate', { valid: false, error: msg })
    }
  } else if (props.language === 'xml') {
    try {
      const parser = new DOMParser()
      const doc = parser.parseFromString(value, 'application/xml')
      const parseError = doc.querySelector('parsererror')
      if (parseError) {
        errorMsg.value = parseError.textContent.substring(0, 200)
        emit('validate', { valid: false, error: errorMsg.value })
      } else {
        emit('validate', { valid: true })
      }
    } catch (e) {
      errorMsg.value = e.message
      emit('validate', { valid: false, error: e.message })
    }
  }
}

const getValue = () => editor ? editor.getValue() : ''

const setValue = (val) => {
  if (editor) {
    isExternalUpdate = true
    editor.setValue(val || '')
    isExternalUpdate = false
  }
}

const getEditor = () => editor

onMounted(() => {
  if (!editorRef.value) return

  editor = CodeMirror(editorRef.value, {
    value: props.modelValue || '',
    mode: modeMap[props.language] || modeMap.text,
    readOnly: props.readonly,
    lineNumbers: true,
    lineWrapping: wrapEnabled.value,
    matchBrackets: true,
    autoCloseBrackets: props.language === 'json',
    autoCloseTags: props.language === 'xml',
    foldGutter: true,
    gutters: ['CodeMirror-linenumbers', 'CodeMirror-foldgutter'],
    styleActiveLine: !props.readonly,
    indentUnit: 2,
    tabSize: 2,
    indentWithTabs: false,
    extraKeys: {
      'Ctrl-Shift-F': () => formatCode(),
      'Ctrl-S': () => {},
      'Cmd-Shift-F': () => formatCode()
    },
    viewportMargin: Infinity
  })

  editor.on('change', () => {
    if (isExternalUpdate) return
    const val = editor.getValue()
    emit('update:modelValue', val)
    emit('change', val)
  })

  editor.on('cursorActivity', () => {
    if (!editor) return
    const pos = editor.getCursor()
    const selected = editor.getSelection()
    if (selected) {
      cursorInfo.value = `行 ${pos.line + 1}:列 ${pos.ch + 1} | 选中 ${selected.length} 字符`
    } else {
      cursorInfo.value = `行 ${pos.line + 1}:列 ${pos.ch + 1}`
    }
  })

  nextTick(() => {
    if (editor) editor.refresh()
  })
})

watch(() => props.modelValue, (newVal) => {
  if (editor && newVal !== editor.getValue()) {
    isExternalUpdate = true
    const cursor = editor.getCursor()
    const scrollInfo = editor.getScrollInfo()
    editor.setValue(newVal || '')
    editor.setCursor(cursor)
    editor.scrollTo(scrollInfo.left, scrollInfo.top)
    isExternalUpdate = false
  }
})

watch(() => props.language, (newLang) => {
  if (editor) {
    editor.setOption('mode', modeMap[newLang] || modeMap.text)
    editor.setOption('autoCloseBrackets', newLang === 'json')
    editor.setOption('autoCloseTags', newLang === 'xml')
  }
})

watch(() => props.readonly, (val) => {
  if (editor) editor.setOption('readOnly', val)
})

onUnmounted(() => {
  editor = null
})

defineExpose({ formatCode, compressCode, validate, getValue, setValue, getEditor })
</script>

<style scoped>
.code-editor {
  display: flex;
  flex-direction: column;
  height: v-bind(height);
  min-height: 0;
  border: 1.5px solid var(--border-color);
  border-radius: var(--radius-lg);
  overflow: hidden;
  background: var(--bg-container);
  transition: border-color var(--transition-base), box-shadow var(--transition-base);
}

.code-editor:focus-within {
  border-color: var(--color-primary);
  box-shadow: 0 0 0 3px var(--color-primary-light);
}

.editor-toolbar {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 4px 10px;
  background: var(--bg-muted);
  border-bottom: 1px solid var(--border-color-light);
  min-height: 28px;
  flex-shrink: 0;
}

.toolbar-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.toolbar-right {
  display: flex;
  align-items: center;
  gap: 4px;
}

.lang-badge {
  font-size: 11px;
  font-weight: var(--font-weight-bold);
  color: var(--color-primary);
  padding: 1px 8px;
  background: var(--color-primary-light);
  border-radius: var(--radius-sm);
  letter-spacing: 0.5px;
}

.cursor-pos {
  font-size: 11px;
  color: var(--text-muted);
  font-family: 'Consolas', 'Monaco', monospace;
}

.toolbar-btn {
  padding: 2px 10px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-sm);
  background: var(--bg-container);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  transition: all var(--transition-base);
}

.toolbar-btn:hover {
  border-color: var(--color-primary);
  color: var(--color-primary);
  background: var(--color-primary-light);
}

.toolbar-btn.active {
  background: var(--color-primary);
  color: var(--text-inverse);
  border-color: var(--color-primary);
}

.editor-container {
  flex: 1;
  min-height: 0;
  overflow: hidden;
}

.editor-container :deep(.CodeMirror) {
  height: 100%;
  font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
  font-size: 13px;
  line-height: 1.6;
  background: var(--bg-container);
  color: var(--text-main);
}

.editor-container :deep(.CodeMirror-gutters) {
  background: var(--bg-muted);
  border-right: 1px solid var(--border-color-light);
  color: var(--text-muted);
}

.editor-container :deep(.CodeMirror-linenumber) {
  color: var(--text-muted);
  font-size: 12px;
}

.editor-container :deep(.CodeMirror-cursor) {
  border-left-color: var(--color-primary);
}

.editor-container :deep(.CodeMirror-selected) {
  background: rgba(96, 165, 250, 0.15) !important;
}

.editor-container :deep(.CodeMirror-activeline-background) {
  background: var(--bg-hover) !important;
}

.editor-container :deep(.CodeMirror-matchingbracket) {
  color: var(--color-primary) !important;
  font-weight: bold;
  text-decoration: underline;
}

.editor-container :deep(.CodeMirror-foldgutter) {
  width: 16px;
}

.editor-container :deep(.CodeMirror-foldgutter-open),
.editor-container :deep(.CodeMirror-foldgutter-folded) {
  color: var(--text-muted);
  cursor: pointer;
}

.editor-container :deep(.CodeMirror-foldgutter-open:after) {
  content: "▾";
}

.editor-container :deep(.CodeMirror-foldgutter-folded:after) {
  content: "▸";
}

.editor-error {
  padding: 6px 10px;
  background: rgba(248, 113, 113, 0.08);
  border-top: 1px solid var(--color-danger);
  color: var(--color-danger);
  font-size: 12px;
  font-family: 'Consolas', 'Monaco', monospace;
  flex-shrink: 0;
  max-height: 60px;
  overflow-y: auto;
}

.is-readonly .editor-container :deep(.CodeMirror) {
  background: var(--bg-hover);
  cursor: default;
}

:deep(.CodeMirror-dialog) {
  background: var(--bg-container);
  border-bottom: 1px solid var(--border-color);
  color: var(--text-main);
  padding: 4px 8px;
}

:deep(.Code-dialog input) {
  background: var(--bg-container);
  color: var(--text-main);
  border: 1px solid var(--border-color);
}
</style>
