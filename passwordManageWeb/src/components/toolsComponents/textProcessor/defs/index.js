// @Description: 操作注册表 - 统一管理所有文本处理操作
// 按分类导入操作定义，支持自由组合、可重复块

import includeLines from './filter/includeLines.js'
import lineNumber from './filter/lineNumber.js'
import lengthFilter from './filter/lengthFilter.js'
import removeBlank from './filter/removeBlank.js'
import contextLines from './filter/contextLines.js'

import textReplace from './replace/textReplace.js'
import regexReplace from './replace/regexReplace.js'
import replaceWithIndex from './replace/replaceWithIndex.js'

import caseTransform from './transform/caseTransform.js'
import encodeTransform from './transform/encodeTransform.js'
import deleteChars from './transform/deleteChars.js'
import reverseText from './transform/reverseText.js'
import squeezeChars from './transform/squeezeChars.js'

import splitBySeparator from './structure/splitBySeparator.js'
import extractFields from './structure/extractFields.js'
import mergeLines from './structure/mergeLines.js'
import tokenize from './structure/tokenize.js'

import sortLines from './sort/sortLines.js'
import sortByField from './sort/sortByField.js'
import dedupLines from './sort/dedupLines.js'

import trimBlank from './truncate/trimBlank.js'
import headTail from './truncate/headTail.js'
import removeComments from './truncate/removeComments.js'

import statsCounter from './stats/statsCounter.js'
import wordFrequency from './stats/wordFrequency.js'

import regexExtract from './extract/regexExtract.js'
import extractCommon from './extract/extractCommon.js'

import insertContent from './format/insertContent.js'
import wrapBlock from './format/wrapBlock.js'

// 所有操作注册表
const operations = {
  // 筛选类
  'filter.includeLines': includeLines,
  'filter.lineNumber': lineNumber,
  'filter.lengthFilter': lengthFilter,
  'filter.removeBlank': removeBlank,
  'filter.contextLines': contextLines,

  // 替换类
  'replace.text': textReplace,
  'replace.regex': regexReplace,
  'replace.replaceWithIndex': replaceWithIndex,

  // 变换类
  'transform.case': caseTransform,
  'transform.encode': encodeTransform,
  'transform.deleteChars': deleteChars,
  'transform.reverse': reverseText,
  'transform.squeeze': squeezeChars,

  // 结构类
  'structure.splitBySeparator': splitBySeparator,
  'structure.extractFields': extractFields,
  'structure.mergeLines': mergeLines,
  'structure.tokenize': tokenize,

  // 排序去重类
  'sort.sortLines': sortLines,
  'sort.sortByField': sortByField,
  'sort.dedup': dedupLines,

  // 截取类
  'truncate.trimBlank': trimBlank,
  'truncate.headTail': headTail,
  'truncate.removeComments': removeComments,

  // 统计类（只读）
  'stats.counter': statsCounter,
  'stats.wordFrequency': wordFrequency,

  // 提取类
  'extract.regex': regexExtract,
  'extract.common': extractCommon,

  // 格式化类
  'format.insertContent': insertContent,
  'format.wrapBlock': wrapBlock
}

// @Description: 获取操作定义
// @param type 操作类型
// @return 操作定义对象或 null
export function getOperation(type) {
  return operations[type] || null
}

// @Description: 执行操作
// @param type 操作类型
// @param input 输入文本
// @param config 配置对象
// @return 处理后的文本
export function executeOperation(type, input, config) {
  const op = operations[type]
  if (!op) return input
  return op.process(input, config)
}

// @Description: 获取默认配置
// @param type 操作类型
// @return 默认配置对象
export function getDefaultConfig(type) {
  const op = operations[type]
  return op ? { ...op.defaultConfig } : {}
}

// @Description: 获取分类信息
// @return 分类列表 [{key, name, icon}]
export function getCategories() {
  const categoryMap = {}
  Object.values(operations).forEach(op => {
    if (!categoryMap[op.category]) {
      categoryMap[op.category] = {
        key: op.category,
        name: op.name.substring(0, 2) + '类',
        icon: op.icon,
        operations: []
      }
    }
    categoryMap[op.category].operations.push({
      type: op.type,
      name: op.name,
      icon: op.icon,
      description: op.description
    })
  })
  return Object.values(categoryMap)
}

// @Description: 获取所有操作列表（扁平化）
// @return 操作列表 [{type, name, category, icon, description}]
export function getAllOperations() {
  return Object.values(operations).map(op => ({
    type: op.type,
    name: op.name,
    category: op.category,
    icon: op.icon,
    description: op.description
  }))
}

export default operations
