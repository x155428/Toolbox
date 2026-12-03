// @Description: 管线执行引擎 - 按顺序执行文本处理步骤

import { isTextOverLimit, MAX_TEXT_SIZE } from './textSize.js'

// @Description: 执行单个步骤
// @param step 步骤对象 {id, type, config, enabled}
// @param input 输入文本
// @param executeOp 操作执行函数
// @return {Array} [处理结果, 错误信息]
function executeStep(step, input, executeOp) {
  if (!step.enabled) return [input, null]
  try {
    return [executeOp(step.type, input, step.config), null]
  } catch (e) {
    return [input, e.message || String(e)]
  }
}

// @Description: 执行完整管线
// @param steps 步骤数组
// @param input 输入文本
// @param executeOp 操作执行函数
// @return {Array} [最终结果, 每步中间结果, 错误信息]
export function executePipeline(steps, input, executeOp) {
  if (!input) return ['', [], '']
  if (isTextOverLimit(input)) {
    return ['', [], `文本超过 ${MAX_TEXT_SIZE / 1024 / 1024}MB 限制，请拆分后处理`]
  }

  let currentText = input
  const stepResults = []

  for (const step of steps) {
    const [out, error] = executeStep(step, currentText, executeOp)
    stepResults.push({
      stepId: step.id,
      type: step.type,
      input: currentText,
      output: out,
      error
    })
    if (!error) {
      currentText = out
    }
    // 某步出错不中止，保留上一步结果继续
  }

  return [currentText, stepResults, '']
}
