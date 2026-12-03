<template>
  <div class="text-processor" @mouseup="stopResize" @mousemove="onResize">
    <div ref="layoutRef" class="tp-layout"
      :style="{ '--left-w': leftWidth + 'px', '--right-w': rightWidth + 'px' }">

      <!-- 左侧：操作库 -->
      <div class="tp-left">
        <div class="tp-panel-header">
          <span>操作库</span>
          <button @click="toggleLeft" class="btn-icon" title="折叠">◀</button>
        </div>
        <div v-show="leftVisible" class="tp-panel-body">
          <OperationLibrary @add-op="onAddOp" @drag-op="onDragOp" />
        </div>
      </div>

      <div class="splitter-v" @mousedown.stop="startSplitResize('left', $event)"></div>

      <!-- 中间：工作区 -->
      <div class="tp-mid">
        <!-- 输入区 -->
        <div class="input-section" :style="{ height: inputHeight + 'px' }">
          <div class="section-header">
            <span>输入文本</span>
            <div class="header-actions">
              <label class="upload-btn">
                上传文件
                <input type="file" @change="handleFileUpload" style="display: none" />
              </label>
              <button @click="store.clearInput" class="btn-icon" title="清空">✕</button>
            </div>
          </div>
          <textarea v-model="store.inputText"
            class="text-area input-area"
            placeholder="在此输入或粘贴要处理的文本..."
            @input="onInputChange"></textarea>
          <div class="resize-handle-h" @mousedown.stop="startInputResize"></div>
        </div>

        <!-- 处理链列表 -->
        <div class="chain-section">
          <div class="chain-header">
            <span>处理链</span>
            <span class="chain-count">{{ store.steps.length }} 步</span>
            <div class="chain-actions">
              <button @click="showPresets = !showPresets" class="btn-sm" title="预设方案">预设</button>
              <button @click="store.clearSteps" class="btn-sm btn-danger" title="清空">清空</button>
            </div>
          </div>
          <div v-if="showPresets" class="preset-bar">
            <span v-for="p in presets" :key="p.name"
              class="preset-item" @click="applyPreset(p)">
              {{ p.icon }} {{ p.name }}
            </span>
          </div>
          <div class="chain-list">
            <div v-for="(step, idx) in store.steps" :key="step.id"
              draggable="true"
              @dragstart="onChainDragStart($event, idx)"
              @dragover.prevent
              @drop="onChainDrop($event, idx)"
              :class="['chain-item', { 'selected': store.selectedStepIdx === idx, 'disabled-step': !step.enabled }]"
              @click="store.selectedStepIdx = idx">
              <span class="step-index">{{ idx + 1 }}</span>
              <span class="processor-icon">{{ getOpIcon(step.type) }}</span>
              <span class="processor-label">{{ getOpName(step.type) }}</span>
              <span v-if="getStepError(idx)" class="error-badge">⚠</span>
              <span v-else-if="step.enabled" class="enabled-dot"></span>
              <span v-else class="disabled-dot"></span>
              <div class="chain-item-actions" @click.stop>
                <button @click="store.toggleStepEnabled(idx)" class="btn-sm"
                  :class="{ disabled: !step.enabled }">
                  {{ step.enabled ? '禁用' : '启用' }}
                </button>
                <button @click="store.duplicateStep(idx)" class="btn-sm" title="复制">复制</button>
                <button @click="store.moveStep(idx, -1)" class="btn-sm" :disabled="idx === 0">↑</button>
                <button @click="store.moveStep(idx, 1)" class="btn-sm"
                  :disabled="idx === store.steps.length - 1">↓</button>
                <button @click="store.removeStep(idx)" class="btn-sm btn-danger" title="删除">✕</button>
              </div>
            </div>
            <div v-if="store.steps.length === 0" class="empty-chain">
              暂无操作，从左侧添加或使用预设
            </div>
          </div>
        </div>

        <!-- 配置面板 -->
        <div class="config-section">
          <ConfigPanel :step="currentStep" @config-change="onConfigChange" />
        </div>
      </div>

      <div class="splitter-v" @mousedown.stop="startSplitResize('right', $event)"></div>

      <!-- 右侧：结果区 -->
      <div class="tp-right">
        <div class="tp-panel-header">
          <span>结果</span>
          <div class="header-actions">
            <button v-if="store.stepResults.length > 0"
              @click="showPreview = !showPreview" class="btn-sm">
              {{ showPreview ? '最终' : '中间' }}
            </button>
            <button @click="copyResult" class="btn-icon" :disabled="!store.finalResult" title="复制">📋</button>
          </div>
        </div>
        <div class="tp-panel-body">
          <div class="result-section">
            <div v-if="store.execStatus"
              :class="['status-badge', store.execStatus.includes('失败') ? 'status-err' : 'status-ok']">
              {{ store.execStatus }}
              <span v-if="store.executionTime"> | {{ store.executionTime }}ms</span>
            </div>
            <textarea v-show="!showPreview"
              v-model="store.finalResult"
              class="text-area result-area"
              readonly
              placeholder="处理结果将在此显示..."></textarea>
            <div v-show="showPreview" class="preview-container">
              <div v-for="(r, i) in store.stepResults" :key="i" class="preview-block">
                <div class="preview-label">
                  步骤 {{ i + 1 }}: {{ getOpName(r.type) }}
                  <span v-if="r.error" class="error-badge">{{ r.error }}</span>
                </div>
                <div class="preview-io">
                  <div class="preview-pane">
                    <div class="preview-sublabel">输入</div>
                    <pre class="preview-content">{{ truncateText(r.input) }}</pre>
                  </div>
                  <div class="preview-pane">
                    <div class="preview-sublabel">输出</div>
                    <pre class="preview-content" :class="{ 'has-error': r.error }">
                      {{ r.error ? '错误: ' + r.error : truncateText(r.output) }}</pre>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>

      <div v-if="toastMsg" class="toast">{{ toastMsg }}</div>
    </div>
  </div>
</template>

<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { useChainStore } from './stores/chainStore.js'
import { getOperation } from './defs/index.js'
import { getPresets } from './presets/index.js'
import { isFileOverLimit, getTextSizeDesc } from './utils/textSize.js'
import OperationLibrary from './components/OperationLibrary.vue'
import ConfigPanel from './components/ConfigPanel.vue'

const store = useChainStore()

// @Description: 布局状态
const layoutRef = ref(null)
const leftWidth = ref(240)
const rightWidth = ref(280)
const inputHeight = ref(140)
const leftVisible = ref(true)
const showPreview = ref(false)
const showPresets = ref(false)
const toastMsg = ref('')
const presets = getPresets()
let resizing = null

// @Description: 当前选中步骤
const currentStep = computed(() => {
  if (store.selectedStepIdx === null) return null
  return store.steps[store.selectedStepIdx]
})

// @Description: 获取操作图标
function getOpIcon(type) {
  return getOperation(type)?.icon || '❓'
}

// @Description: 获取操作名称
function getOpName(type) {
  return getOperation(type)?.name || type
}

// @Description: 获取步骤错误
function getStepError(idx) {
  const r = store.stepResults[idx]
  return r?.error || null
}

// @Description: 添加操作
function onAddOp(type) {
  store.addStep(type)
  execute()
}

// @Description: 拖拽操作
function onDragOp(type) {
  // 拖拽到链上由 onChainDrop 处理
}

// @Description: 输入变更
function onInputChange() {
  execute()
}

// @Description: 配置变更
function onConfigChange() {
  execute()
}

// @Description: 执行管线
function execute() {
  store.executeChain()
}

// @Description: 处理链拖拽
function onChainDragStart(e, idx) {
  e.dataTransfer.effectAllowed = 'move'
  e.dataTransfer.setData('text/plain', String(idx))
}

// @Description: 处理链放置
function onChainDrop(e, idx) {
  e.preventDefault()
  const fromIdx = parseInt(e.dataTransfer.getData('text/plain'), 10)
  if (!isNaN(fromIdx)) {
    store.reorderStep(fromIdx, idx)
    execute()
  }
}

// @Description: 应用预设
function applyPreset(preset) {
  const steps = preset.buildSteps()
  store.addPresetSteps(steps)
  execute()
  showToast(`已应用预设: ${preset.name}`)
}

// @Description: 上传文件处理
function handleFileUpload(e) {
  const file = e.target.files[0]
  if (!file) return

  if (isFileOverLimit(file)) {
    showToast(`文件超过 10MB 限制`)
    e.target.value = ''
    return
  }

  const reader = new FileReader()
  reader.onload = (ev) => {
    store.inputText = ev.target.result
    execute()
    showToast(`已加载: ${file.name} (${getTextSizeDesc(store.inputText)})`)
  }
  reader.readAsText(file)
  e.target.value = ''
}

// @Description: 复制结果
async function copyResult() {
  if (!store.finalResult) return
  try {
    await navigator.clipboard.writeText(store.finalResult)
    showToast('已复制到剪贴板')
  } catch {
    const ta = document.createElement('textarea')
    ta.value = store.finalResult
    ta.style.position = 'fixed'
    ta.style.left = '-9999px'
    document.body.appendChild(ta)
    ta.select()
    document.execCommand('copy')
    document.body.removeChild(ta)
    showToast('已复制到剪贴板')
  }
}

// @Description: 截断预览文本
function truncateText(text) {
  if (!text) return ''
  if (text.length > 2000) return text.substring(0, 2000) + '\n... (截断)'
  return text
}

// @Description: 显示提示
function showToast(msg) {
  toastMsg.value = msg
  setTimeout(() => { toastMsg.value = '' }, 1500)
}

// @Description: 折叠左侧
function toggleLeft() {
  leftVisible.value = !leftVisible.value
}

// @Description: 布局调整
function startSplitResize(side, e) {
  resizing = { type: 'split', side, startX: e.clientX, startLeft: leftWidth.value, startRight: rightWidth.value }
}

function startInputResize(e) {
  resizing = { type: 'input', startY: e.clientY, startH: inputHeight.value }
}

function onResize(e) {
  if (!resizing) return
  if (resizing.type === 'split') {
    const dx = e.clientX - resizing.startX
    if (resizing.side === 'left') {
      leftWidth.value = Math.max(150, Math.min(400, resizing.startLeft + dx))
    } else {
      rightWidth.value = Math.max(200, Math.min(600, resizing.startRight - dx))
    }
  } else if (resizing.type === 'input') {
    const dy = e.clientY - resizing.startY
    inputHeight.value = Math.max(80, Math.min(400, resizing.startH + dy))
  }
}

function stopResize() {
  resizing = null
}

onMounted(() => {
  document.addEventListener('dragover', (e) => e.preventDefault())
})

onUnmounted(() => {
  resizing = null
})
</script>

<style scoped>
.text-processor {
  height: 100%;
  display: flex;
  flex-direction: column;
}

.tp-layout {
  flex: 1;
  display: flex;
  min-height: 0;
  overflow: hidden;
}

.tp-left,
.tp-right {
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
  flex-shrink: 0;
}

.tp-left {
  width: var(--left-w);
  border-right: 1px solid var(--border-color-light);
}

.tp-right {
  width: var(--right-w);
  border-left: 1px solid var(--border-color-light);
}

.tp-mid {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.tp-panel-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 8px 12px;
  background: var(--bg-muted);
  border-bottom: 1px solid var(--border-color-light);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-bold);
  color: var(--text-secondary);
  flex-shrink: 0;
}

.tp-panel-body {
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.splitter-v {
  width: 5px;
  cursor: col-resize;
  background: var(--border-color-light);
  flex-shrink: 0;
  transition: background var(--transition-base);
}

.splitter-v:hover,
.splitter-v:active {
  background: var(--color-primary);
}

.resize-handle-h {
  height: 4px;
  cursor: row-resize;
  background: var(--border-color-light);
  flex-shrink: 0;
  transition: background var(--transition-base);
}

.resize-handle-h:hover,
.resize-handle-h:active {
  background: var(--color-primary);
}

.input-section {
  display: flex;
  flex-direction: column;
  flex-shrink: 0;
  position: relative;
  overflow: hidden;
}

.section-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 6px 10px;
  background: var(--bg-muted);
  border-radius: var(--radius-md) var(--radius-md) 0 0;
  border: 1px solid var(--border-color-light);
  border-bottom: none;
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-bold);
  color: var(--text-secondary);
  flex-shrink: 0;
}

.header-actions {
  display: flex;
  gap: var(--space-xs);
  align-items: center;
}

.upload-btn {
  padding: 3px 10px;
  border: 1.5px solid var(--border-color);
  border-radius: var(--radius-sm);
  background: var(--bg-container);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  transition: all var(--transition-base);
}

.upload-btn:hover {
  border-color: var(--color-primary);
  color: var(--color-primary);
}

.text-area {
  width: 100%;
  min-height: 100px;
  padding: 10px;
  border: 1.5px solid var(--border-color);
  border-radius: 0 0 var(--radius-md) var(--radius-md);
  background: var(--bg-container);
  color: var(--text-main);
  font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
  font-size: var(--font-size-sm);
  line-height: var(--line-height-normal);
  resize: none;
  transition: border-color var(--transition-base);
}

.text-area:focus {
  outline: none;
  border-color: var(--color-primary);
  box-shadow: 0 0 0 2px var(--color-primary-light);
}

.input-section .text-area {
  flex: 1;
  min-height: 0;
}

.chain-section {
  display: flex;
  flex-direction: column;
  flex-shrink: 0;
  border: 1.5px solid var(--border-color);
  border-radius: var(--radius-lg);
  overflow: hidden;
  background: var(--bg-container);
  margin: var(--space-sm) 0;
}

.chain-header {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  padding: 6px 10px;
  background: var(--bg-muted);
  border-bottom: 1px solid var(--border-color-light);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-bold);
  color: var(--text-secondary);
  flex-shrink: 0;
}

.chain-count {
  font-size: 10px;
  padding: 1px 6px;
  background: var(--bg-container);
  border: 1px solid var(--border-color-light);
  border-radius: var(--radius-sm);
  color: var(--text-muted);
}

.chain-actions {
  margin-left: auto;
  display: flex;
  gap: var(--space-xs);
}

.preset-bar {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  padding: 6px 10px;
  background: var(--bg-hover);
  border-bottom: 1px solid var(--border-color-light);
  flex-shrink: 0;
}

.preset-item {
  padding: 2px 8px;
  background: var(--bg-container);
  border: 1px solid var(--border-color);
  border-radius: var(--radius-sm);
  cursor: pointer;
  font-size: 11px;
  transition: all var(--transition-base);
}

.preset-item:hover {
  border-color: var(--color-primary);
  color: var(--color-primary);
}

.chain-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 4px;
}

.chain-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 8px;
  border-radius: var(--radius-md);
  cursor: pointer;
  transition: all var(--transition-base);
  user-select: none;
  border: 1.5px solid transparent;
}

.chain-item:hover {
  background: var(--bg-hover);
}

.chain-item.selected {
  background: var(--color-primary-light);
  border-color: var(--color-primary);
}

.chain-item.disabled-step {
  opacity: 0.55;
}

.step-index {
  width: 18px;
  height: 18px;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 10px;
  font-weight: var(--font-weight-bold);
  color: var(--text-muted);
  background: var(--bg-muted);
  border-radius: var(--radius-full);
  flex-shrink: 0;
}

.chain-item.selected .step-index {
  background: var(--color-primary);
  color: var(--text-inverse);
}

.processor-icon {
  font-size: 14px;
  flex-shrink: 0;
}

.processor-label {
  font-weight: var(--font-weight-bold);
  color: var(--text-main);
  font-size: 11px;
  font-family: 'Consolas', 'Monaco', monospace;
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.error-badge {
  color: var(--color-danger);
  font-size: 12px;
  flex-shrink: 0;
}

.enabled-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--color-success);
  flex-shrink: 0;
}

.disabled-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--text-muted);
  flex-shrink: 0;
}

.chain-item-actions {
  display: flex;
  gap: 2px;
  flex-shrink: 0;
  opacity: 0;
  transition: opacity var(--transition-base);
}

.chain-item:hover .chain-item-actions,
.chain-item.selected .chain-item-actions {
  opacity: 1;
}

.empty-chain {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px 10px;
  color: var(--text-muted);
  font-size: 11px;
}

.config-section {
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
  border: 1.5px solid var(--border-color);
  border-radius: var(--radius-lg);
  background: var(--bg-container);
  padding: var(--space-sm);
}

.result-section {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  overflow: hidden;
}

.status-badge {
  padding: 4px 10px;
  border-radius: var(--radius-sm);
  font-size: 11px;
  font-weight: var(--font-weight-bold);
  margin: var(--space-sm);
}

.status-ok {
  background: rgba(74, 222, 128, 0.15);
  color: var(--color-success);
}

.status-err {
  background: rgba(248, 113, 113, 0.15);
  color: var(--color-danger);
}

.result-area {
  flex: 1;
  min-height: 0;
  background: var(--bg-muted);
}

.preview-container {
  flex: 1;
  overflow-y: auto;
  padding: var(--space-sm);
}

.preview-block {
  margin-bottom: var(--space-md);
  border: 1px solid var(--border-color-light);
  border-radius: var(--radius-md);
  overflow: hidden;
}

.preview-label {
  padding: 4px 8px;
  background: var(--bg-muted);
  font-size: 11px;
  font-weight: var(--font-weight-bold);
  color: var(--text-secondary);
  border-bottom: 1px solid var(--border-color-light);
  display: flex;
  align-items: center;
  gap: var(--space-sm);
}

.preview-io {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 1px;
  background: var(--border-color-light);
}

.preview-pane {
  background: var(--bg-container);
  overflow: hidden;
}

.preview-sublabel {
  padding: 3px 8px;
  background: var(--bg-hover);
  font-size: 10px;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-color-light);
}

.preview-content {
  padding: 6px 8px;
  max-height: 150px;
  overflow-y: auto;
  font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
  font-size: 11px;
  color: var(--text-main);
  background: var(--bg-container);
  margin: 0;
  white-space: pre-wrap;
  word-break: break-all;
}

.preview-content.has-error {
  color: var(--color-danger);
}

.btn-sm {
  padding: 2px 6px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-sm);
  background: var(--bg-container);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 10px;
  transition: all var(--transition-base);
}

.btn-sm:hover:not(:disabled) {
  border-color: var(--color-primary);
  color: var(--color-primary);
}

.btn-sm:disabled {
  opacity: 0.3;
  cursor: not-allowed;
}

.btn-sm.disabled {
  color: var(--text-muted);
}

.btn-sm.btn-danger {
  color: var(--color-danger);
  border-color: var(--color-danger);
}

.btn-sm.btn-danger:hover {
  background: rgba(248, 113, 113, 0.1);
}

.btn-icon {
  padding: 4px 8px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-sm);
  background: var(--bg-container);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 12px;
  transition: all var(--transition-base);
}

.btn-icon:hover:not(:disabled) {
  border-color: var(--color-primary);
  color: var(--color-primary);
}

.btn-icon:disabled {
  opacity: 0.3;
  cursor: not-allowed;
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

@media (max-width: 768px) {
  .tp-layout {
    flex-direction: column;
  }
  .tp-left,
  .tp-right {
    width: 100% !important;
  }
  .splitter-v {
    display: none;
  }
  .preview-io {
    grid-template-columns: 1fr;
  }
}
</style>
