// @Description: 处理链 Pinia Store - 管理文本处理链状态
import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { executeOperation, getDefaultConfig } from '../defs/index.js'
import { executePipeline } from '../utils/pipeline.js'

// @Description: 处理链 Store
export const useChainStore = defineStore('chainStore', () => {
  // 输入文本
  const inputText = ref('')
  // 处理链步骤
  const steps = ref([])
  // 选中步骤索引
  const selectedStepIdx = ref(null)
  // 最终结果
  const finalResult = ref('')
  // 每步中间结果
  const stepResults = ref([])
  // 执行状态
  const execStatus = ref('')
  // 执行耗时
  const executionTime = ref(null)
  // 步骤 ID 计数器
  const stepIdCounter = ref(0)

  // @Description: 是否有输入或步骤
  const hasInputOrChain = computed(() =>
    inputText.value.trim() || steps.value.length > 0)

  // @Description: 添加步骤
  // @param type 操作类型
  function addStep(type) {
    steps.value.push({
      id: 'step_' + (++stepIdCounter.value),
      type,
      config: getDefaultConfig(type),
      enabled: true
    })
    selectedStepIdx.value = steps.value.length - 1
  }

  // @Description: 删除步骤
  // @param idx 步骤索引
  function removeStep(idx) {
    steps.value.splice(idx, 1)
    if (selectedStepIdx.value !== null) {
      if (selectedStepIdx.value === idx) {
        selectedStepIdx.value = steps.value.length > 0
          ? Math.min(idx, steps.value.length - 1) : null
      } else if (selectedStepIdx.value > idx) {
        selectedStepIdx.value--
      }
    }
  }

  // @Description: 复制步骤
  // @param idx 步骤索引
  function duplicateStep(idx) {
    const step = steps.value[idx]
    steps.value.splice(idx + 1, 0, {
      id: 'step_' + (++stepIdCounter.value),
      type: step.type,
      config: { ...step.config },
      enabled: step.enabled
    })
    selectedStepIdx.value = idx + 1
  }

  // @Description: 移动步骤
  // @param idx 步骤索引
  // @param dir 方向 -1上 1下
  function moveStep(idx, dir) {
    const target = idx + dir
    if (target < 0 || target >= steps.value.length) return
    const arr = [...steps.value]
    const [item] = arr.splice(idx, 1)
    arr.splice(target, 0, item)
    steps.value = arr
    if (selectedStepIdx.value === idx) {
      selectedStepIdx.value = target
    }
  }

  // @Description: 拖拽重排步骤
  // @param fromIdx 源索引
  // @param toIdx 目标索引
  function reorderStep(fromIdx, toIdx) {
    if (fromIdx === toIdx) return
    const arr = [...steps.value]
    const [item] = arr.splice(fromIdx, 1)
    arr.splice(toIdx, 0, item)
    steps.value = arr
    if (selectedStepIdx.value === fromIdx) {
      selectedStepIdx.value = toIdx
    }
  }

  // @Description: 切换步骤启用状态
  // @param idx 步骤索引
  function toggleStepEnabled(idx) {
    steps.value[idx].enabled = !steps.value[idx].enabled
  }

  // @Description: 更新步骤配置
  // @param idx 步骤索引
  // @param config 新配置
  function updateStepConfig(idx, config) {
    steps.value[idx].config = { ...config }
  }

  // @Description: 执行管线
  function executeChain() {
    const startTime = performance.now()
    execStatus.value = ''
    const [result, results, error] = executePipeline(
      steps.value, inputText.value, executeOperation)
    if (error) {
      finalResult.value = ''
      stepResults.value = []
      executionTime.value = null
      execStatus.value = '失败: ' + error
      return
    }
    finalResult.value = result
    stepResults.value = results
    executionTime.value = Math.round(performance.now() - startTime)
    execStatus.value = '成功'
  }

  // @Description: 清空输入
  function clearInput() {
    inputText.value = ''
    finalResult.value = ''
    execStatus.value = ''
    executionTime.value = null
    stepResults.value = []
  }

  // @Description: 从预设添加步骤
  // @param presetSteps 预设步骤数组
  function addPresetSteps(presetSteps) {
    steps.value.push(...presetSteps)
  }

  // @Description: 清空所有步骤
  function clearSteps() {
    steps.value = []
    selectedStepIdx.value = null
    stepResults.value = []
  }

  return {
    inputText, steps, selectedStepIdx, finalResult, stepResults,
    execStatus, executionTime, stepIdCounter,
    hasInputOrChain,
    addStep, removeStep, duplicateStep, moveStep, reorderStep,
    toggleStepEnabled, updateStepConfig, executeChain, clearInput,
    addPresetSteps, clearSteps
  }
})
