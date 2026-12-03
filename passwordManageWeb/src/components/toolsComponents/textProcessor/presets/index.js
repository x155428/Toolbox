// @Description: 预设方案库 - 常用文本处理场景一键应用
// 每个预设生成一个 steps 数组，可直接添加到管线

// @Description: 生成步骤 ID
let stepCounter = 0
function genId() {
  return 'step_' + (++stepCounter)
}

// @Description: 预设列表
export const presets = [
  {
    name: '去注释',
    icon: '🧹',
    description: '去除行尾注释和空行',
    buildSteps() {
      return [
        { id: genId(), type: 'truncate.removeComments', config: { prefix: '//' }, enabled: true },
        { id: genId(), type: 'filter.removeBlank', config: { trimOnly: false }, enabled: true }
      ]
    }
  },
  {
    name: 'CSV转表格',
    icon: '📊',
    description: '将CSV文本转为对齐表格',
    buildSteps() {
      return [
        { id: genId(), type: 'structure.extractFields', config: { separator: ',', fields: '1-10', complement: false, outputSeparator: '  |  ' }, enabled: true }
      ]
    }
  },
  {
    name: '日志错误提取',
    icon: '🔍',
    description: '提取日志中的 ERROR 行',
    buildSteps() {
      return [
        { id: genId(), type: 'filter.includeLines', config: { pattern: 'ERROR', regex: false, ignoreCase: true, mode: 'include' }, enabled: true }
      ]
    }
  },
  {
    name: '去重排序',
    icon: '📶',
    description: '去重后按字典序排序',
    buildSteps() {
      return [
        { id: genId(), type: 'sort.dedup', config: { mode: 'global', ignoreCase: false, showCount: false }, enabled: true },
        { id: genId(), type: 'sort.sortLines', config: { mode: 'dictionary', order: 'asc', ignoreCase: false }, enabled: true }
      ]
    }
  },
  {
    name: '去空行去首尾',
    icon: '🧹',
    description: '去除空行和行首尾空白',
    buildSteps() {
      return [
        { id: genId(), type: 'truncate.trimBlank', config: { mode: 'both' }, enabled: true },
        { id: genId(), type: 'filter.removeBlank', config: { trimOnly: false }, enabled: true }
      ]
    }
  },
  {
    name: 'Base64解码',
    icon: '🔐',
    description: 'Base64 解码为 UTF-8',
    buildSteps() {
      return [
        { id: genId(), type: 'transform.encode', config: { from: 'base64', to: 'utf8' }, enabled: true }
      ]
    }
  },
  {
    name: '提取邮箱',
    icon: '📥',
    description: '提取文本中所有邮箱',
    buildSteps() {
      return [
        { id: genId(), type: 'extract.common', config: { type: 'email' }, enabled: true }
      ]
    }
  },
  {
    name: '大小写转大写',
    icon: '🔤',
    description: '全部转为大写',
    buildSteps() {
      return [
        { id: genId(), type: 'transform.case', config: { mode: 'upper' }, enabled: true }
      ]
    }
  }
]

// @Description: 获取所有预设
// @return 预设列表
export function getPresets() {
  return presets
}

// @Description: 按名称查找预设
// @param name 预设名称
// @return 预设对象或 null
export function findPreset(name) {
  return presets.find(p => p.name === name) || null
}
