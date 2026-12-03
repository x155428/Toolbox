<template>
  <div class="json-editor">
    <div class="editor-container">
      <CodeEditor ref="editorRef" v-model="inputJson" language="json" @validate="onValidate" @change="onChange">
        <template #toolbar-left>
          <input type="file" accept=".json" @change="handleFileUpload" ref="fileInput" style="display: none" />
          <button @click="$refs.fileInput.click()" class="toolbar-btn toolbar-btn-primary">上传</button>
          <button @click="loadSample" class="toolbar-btn">示例</button>
          <button @click="clearAll" class="toolbar-btn toolbar-btn-danger">清空</button>
          <span :class="['status-dot', isValid ? 'dot-ok' : hasContent ? 'dot-err' : 'dot-empty']">
            {{ statusText }}
          </span>
        </template>
        <template #toolbar-right>
          <button @click="downloadJson" class="toolbar-btn" :disabled="!hasContent">下载</button>
        </template>
      </CodeEditor>
    </div>

    <div class="stats-bar">
      <span>字符数: {{ inputJson.length }}</span>
      <span v-if="isValid">深度: {{ maxDepth }}</span>
      <span v-if="isValid">键值对: {{ kvCount }}</span>
    </div>
  </div>
</template>

<script setup>
  import { ref, computed } from 'vue'
  import CodeEditor from './CodeEditor.vue'

  const inputJson = ref('')
  const isValid = ref(false)
  const errorMsg = ref('')
  const maxDepth = ref(0)
  const kvCount = ref(0)
  const editorRef = ref(null)
  const fileInput = ref(null)

  const hasContent = computed(() => inputJson.value.trim().length > 0)

  const statusText = computed(() => {
    if (!hasContent.value) return '未输入'
    return isValid.value ? '格式正确' : '格式错误'
  })

  const onValidate = ({ valid, error }) => {
    isValid.value = valid
    errorMsg.value = error || ''
    if (valid) {
      calcStats()
    } else {
      maxDepth.value = 0
      kvCount.value = 0
    }
  }

  const onChange = () => {
    if (isValid.value) {
      calcStats()
    }
  }

  const calcStats = () => {
    maxDepth.value = 0
    kvCount.value = 0
    try {
      const parsed = JSON.parse(inputJson.value)
      walkStats(parsed, 1)
    } catch { }
  }

  const walkStats = (obj, depth) => {
    if (!obj || typeof obj !== 'object') return
    if (depth > maxDepth.value) maxDepth.value = depth
    if (Array.isArray(obj)) {
      obj.forEach(item => walkStats(item, depth + 1))
    } else {
      kvCount.value += Object.keys(obj).length
      Object.values(obj).forEach(v => walkStats(v, depth + 1))
    }
  }

  const downloadJson = () => {
    if (!inputJson.value) return
    const blob = new Blob([inputJson.value], { type: 'application/json;charset=utf-8' })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = 'data.json'
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)
    URL.revokeObjectURL(url)
  }

  const handleFileUpload = (event) => {
    const file = event.target.files[0]
    if (!file) return
    const reader = new FileReader()
    reader.onload = (e) => {
      inputJson.value = e.target.result
    }
    reader.onerror = () => { }
    reader.readAsText(file)
    event.target.value = ''
  }

  const loadSample = () => {
    inputJson.value = JSON.stringify({
      name: "JSON编辑器示例",
      version: "1.0.0",
      features: ["格式化", "压缩", "验证", "语法高亮", "代码折叠"],
      settings: { theme: "auto", fontSize: 13, tabSize: 2 },
      isActive: true,
      lastUpdated: new Date().toISOString()
    }, null, 2)
  }

  const clearAll = () => {
    inputJson.value = ''
    errorMsg.value = ''
    isValid.value = false
    maxDepth.value = 0
    kvCount.value = 0
  }
</script>

<style scoped>
  .json-editor {
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .editor-container {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .editor-container :deep(.toolbar-btn) {
    padding: 2px 10px;
    border: 1px solid var(--border-color);
    border-radius: var(--radius-sm);
    background: var(--bg-container);
    color: var(--text-secondary);
    cursor: pointer;
    font-size: 11px;
    font-weight: var(--font-weight-medium);
    transition: all var(--transition-base);
    white-space: nowrap;
  }

  .editor-container :deep(.toolbar-btn:hover) {
    border-color: var(--color-primary);
    color: var(--color-primary);
    background: var(--color-primary-light);
  }

  .editor-container :deep(.toolbar-btn:disabled) {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .editor-container :deep(.toolbar-btn-primary) {
    background: var(--color-success);
    color: var(--text-inverse);
    border-color: var(--color-success);
  }

  .editor-container :deep(.toolbar-btn-primary:hover) {
    background: var(--color-success-hover);
    border-color: var(--color-success-hover);
    color: var(--text-inverse);
  }

  .editor-container :deep(.toolbar-btn-danger) {
    background: var(--color-danger);
    color: var(--text-inverse);
    border-color: var(--color-danger);
  }

  .editor-container :deep(.toolbar-btn-danger:hover) {
    background: var(--color-danger-hover);
    border-color: var(--color-danger-hover);
    color: var(--text-inverse);
  }

  .status-dot {
    font-size: 11px;
    font-weight: var(--font-weight-bold);
    padding: 1px 8px;
    border-radius: var(--radius-sm);
    letter-spacing: 0.3px;
  }

  .dot-ok {
    background: rgba(74, 222, 128, 0.15);
    color: var(--color-success);
  }

  .dot-err {
    background: rgba(248, 113, 113, 0.15);
    color: var(--color-danger);
  }

  .dot-empty {
    background: var(--bg-muted);
    color: var(--text-muted);
  }

  .stats-bar {
    display: flex;
    gap: var(--space-lg);
    padding: 8px 14px;
    background: var(--bg-muted);
    border-radius: var(--radius-md);
    margin-top: var(--space-sm);
    font-size: var(--font-size-sm);
    color: var(--text-secondary);
    border: 1px solid var(--border-color-light);
  }

  .stats-bar span {
    padding: 2px 8px;
    background: var(--bg-container);
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-color-light);
  }
</style>