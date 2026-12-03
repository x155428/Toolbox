// @Description: 配置字段定义表 - 驱动配置面板动态渲染表单
// 每个操作类型对应一组字段定义，字段类型支持 text/number/checkbox/select/textarea
// enabled 函数用于条件禁用字段

// @Description: 字段类型常量
export const FieldType = {
  TEXT: 'text',
  NUMBER: 'number',
  CHECKBOX: 'checkbox',
  SELECT: 'select',
  TEXTAREA: 'textarea'
}

// @Description: 非空判断辅助
const notEmpty = (v) => v !== '' && v !== null && v !== undefined

// @Description: 配置 Schema 定义表
export const configSchemas = {
  // 筛选类
  'filter.includeLines': [
    { key: 'pattern', label: '匹配内容', type: FieldType.TEXT, placeholder: '输入要匹配的文本或正则' },
    { key: 'regex', label: '使用正则', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) },
    { key: 'ignoreCase', label: '忽略大小写', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) },
    { key: 'mode', label: '模式', type: FieldType.SELECT, options: [
      { value: 'include', label: '保留匹配行' },
      { value: 'exclude', label: '排除匹配行' }
    ] }
  ],
  'filter.lineNumber': [
    { key: 'range', label: '行号范围', type: FieldType.TEXT, placeholder: '如 1,3,5-10,25-' },
    { key: 'mode', label: '模式', type: FieldType.SELECT, options: [
      { value: 'keep', label: '保留范围内' },
      { value: 'remove', label: '删除范围内' }
    ] }
  ],
  'filter.lengthFilter': [
    { key: 'minLen', label: '最小长度', type: FieldType.NUMBER, placeholder: '0' },
    { key: 'maxLen', label: '最大长度', type: FieldType.NUMBER, placeholder: '不填则不限' },
    { key: 'mode', label: '模式', type: FieldType.SELECT, options: [
      { value: 'keep', label: '保留范围内' },
      { value: 'remove', label: '删除范围内' }
    ] }
  ],
  'filter.removeBlank': [
    { key: 'trimOnly', label: '同时去除仅含空白的行', type: FieldType.CHECKBOX }
  ],
  'filter.contextLines': [
    { key: 'pattern', label: '匹配内容', type: FieldType.TEXT, placeholder: '输入要匹配的文本或正则' },
    { key: 'regex', label: '使用正则', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) },
    { key: 'ignoreCase', label: '忽略大小写', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) },
    { key: 'before', label: '前N行', type: FieldType.NUMBER, placeholder: '0', enabled: (c) => notEmpty(c.pattern) },
    { key: 'after', label: '后N行', type: FieldType.NUMBER, placeholder: '0', enabled: (c) => notEmpty(c.pattern) }
  ],

  // 替换类
  'replace.text': [
    { key: 'find', label: '查找内容', type: FieldType.TEXT, placeholder: '要查找的文本' },
    { key: 'replace', label: '替换为', type: FieldType.TEXT, placeholder: '替换后的文本', enabled: (c) => notEmpty(c.find) },
    { key: 'all', label: '全局替换', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.find) },
    { key: 'ignoreCase', label: '忽略大小写', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.find) }
  ],
  'replace.regex': [
    { key: 'pattern', label: '正则表达式', type: FieldType.TEXT, placeholder: '如 \\d{4}-\\d{2}-\\d{2}' },
    { key: 'replacement', label: '替换为', type: FieldType.TEXT, placeholder: '可用 $1 引用捕获组', enabled: (c) => notEmpty(c.pattern) },
    { key: 'all', label: '全局替换', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) },
    { key: 'multiline', label: '多行模式', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) }
  ],
  'replace.replaceWithIndex': [
    { key: 'start', label: '起始值', type: FieldType.NUMBER, placeholder: '1' },
    { key: 'step', label: '步长', type: FieldType.NUMBER, placeholder: '1' },
    { key: 'format', label: '格式', type: FieldType.TEXT, placeholder: '如 [{n}]，留空为纯数字' }
  ],

  // 变换类
  'transform.case': [
    { key: 'mode', label: '模式', type: FieldType.SELECT, options: [
      { value: 'upper', label: '全部大写' },
      { value: 'lower', label: '全部小写' },
      { value: 'capitalize', label: '首字母大写' },
      { value: 'title', label: '标题格式' },
      { value: 'swap', label: '大小写反转' }
    ] }
  ],
  'transform.encode': [
    { key: 'from', label: '源编码', type: FieldType.SELECT, options: [
      { value: 'utf8', label: 'UTF-8' },
      { value: 'base64', label: 'Base64' },
      { value: 'url', label: 'URL' },
      { value: 'html', label: 'HTML实体' },
      { value: 'unicode', label: 'Unicode转义' },
      { value: 'hex', label: 'Hex十六进制' }
    ] },
    { key: 'to', label: '目标编码', type: FieldType.SELECT, options: [
      { value: 'utf8', label: 'UTF-8' },
      { value: 'base64', label: 'Base64' },
      { value: 'url', label: 'URL' },
      { value: 'html', label: 'HTML实体' },
      { value: 'unicode', label: 'Unicode转义' },
      { value: 'hex', label: 'Hex十六进制' }
    ] }
  ],
  'transform.deleteChars': [
    { key: 'chars', label: '要删除的字符', type: FieldType.TEXT, placeholder: '如 abc 或 [a-z]' },
    { key: 'useRegex', label: '作为正则', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.chars) }
  ],
  'transform.reverse': [
    { key: 'level', label: '反转级别', type: FieldType.SELECT, options: [
      { value: 'char', label: '字符级' },
      { value: 'word', label: '单词级' },
      { value: 'line', label: '行级' }
    ] }
  ],
  'transform.squeeze': [
    { key: 'chars', label: '要压缩的字符', type: FieldType.TEXT, placeholder: '留空压缩所有' }
  ],

  // 结构类
  'structure.splitBySeparator': [
    { key: 'separator', label: '分隔符', type: FieldType.TEXT, placeholder: '如 , 或 |' },
    { key: 'keepOriginal', label: '保留原始行', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.separator) }
  ],
  'structure.extractFields': [
    { key: 'separator', label: '分隔符', type: FieldType.TEXT, placeholder: '如 , 或 |' },
    { key: 'fields', label: '字段', type: FieldType.TEXT, placeholder: '如 1,3,5-7', enabled: (c) => notEmpty(c.separator) },
    { key: 'complement', label: '取反（取未选字段）', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.separator) },
    { key: 'outputSeparator', label: '输出分隔符', type: FieldType.TEXT, placeholder: '留空同输入分隔符', enabled: (c) => notEmpty(c.separator) }
  ],
  'structure.mergeLines': [
    { key: 'lineCount', label: '每N行合并', type: FieldType.NUMBER, placeholder: '2' },
    { key: 'separator', label: '合并分隔符', type: FieldType.TEXT, placeholder: '留空无分隔' }
  ],
  'structure.tokenize': [
    { key: 'mode', label: '分词模式', type: FieldType.SELECT, options: [
      { value: 'whitespace', label: '按空白' },
      { value: 'punctuation', label: '按标点' },
      { value: 'regex', label: '按正则' }
    ] },
    { key: 'pattern', label: '正则表达式', type: FieldType.TEXT, placeholder: 'mode为正则时使用', enabled: (c) => c.mode === 'regex' }
  ],

  // 排序去重类
  'sort.sortLines': [
    { key: 'mode', label: '排序模式', type: FieldType.SELECT, options: [
      { value: 'dictionary', label: '字典序' },
      { value: 'numeric', label: '数值' },
      { value: 'natural', label: '自然数' },
      { value: 'length', label: '按长度' },
      { value: 'random', label: '随机' }
    ] },
    { key: 'order', label: '顺序', type: FieldType.SELECT, options: [
      { value: 'asc', label: '升序' },
      { value: 'desc', label: '降序' }
    ] },
    { key: 'ignoreCase', label: '忽略大小写', type: FieldType.CHECKBOX, enabled: (c) => c.mode !== 'random' }
  ],
  'sort.sortByField': [
    { key: 'separator', label: '分隔符', type: FieldType.TEXT, placeholder: '如 , 或 |' },
    { key: 'field', label: '字段号', type: FieldType.NUMBER, placeholder: '1', enabled: (c) => notEmpty(c.separator) },
    { key: 'mode', label: '排序模式', type: FieldType.SELECT, enabled: (c) => notEmpty(c.separator), options: [
      { value: 'dictionary', label: '字典序' },
      { value: 'numeric', label: '数值' }
    ] },
    { key: 'order', label: '顺序', type: FieldType.SELECT, enabled: (c) => notEmpty(c.separator), options: [
      { value: 'asc', label: '升序' },
      { value: 'desc', label: '降序' }
    ] }
  ],
  'sort.dedup': [
    { key: 'mode', label: '去重模式', type: FieldType.SELECT, options: [
      { value: 'global', label: '全局去重' },
      { value: 'consecutive', label: '相邻去重' }
    ] },
    { key: 'ignoreCase', label: '忽略大小写', type: FieldType.CHECKBOX },
    { key: 'showCount', label: '显示次数', type: FieldType.CHECKBOX }
  ],

  // 截取类
  'truncate.trimBlank': [
    { key: 'mode', label: '去除方式', type: FieldType.SELECT, options: [
      { value: 'leading', label: '去行首空白' },
      { value: 'trailing', label: '去行尾空白' },
      { value: 'both', label: '去双侧空白' }
    ] }
  ],
  'truncate.headTail': [
    { key: 'mode', label: '截取方式', type: FieldType.SELECT, options: [
      { value: 'head', label: '前N' },
      { value: 'tail', label: '后N' }
    ] },
    { key: 'count', label: '数量', type: FieldType.NUMBER, placeholder: '10' },
    { key: 'unit', label: '单位', type: FieldType.SELECT, options: [
      { value: 'lines', label: '行' },
      { value: 'bytes', label: '字节' }
    ] },
    { key: 'skip', label: '跳过行数', type: FieldType.NUMBER, placeholder: '0', enabled: (c) => c.unit === 'lines' }
  ],
  'truncate.removeComments': [
    { key: 'prefix', label: '注释前缀', type: FieldType.TEXT, placeholder: '如 // 或 # 或 --' }
  ],

  // 统计类（只读）
  'stats.counter': [
    { key: 'showLines', label: '显示行数', type: FieldType.CHECKBOX },
    { key: 'showWords', label: '显示单词数', type: FieldType.CHECKBOX },
    { key: 'showChars', label: '显示字符数', type: FieldType.CHECKBOX },
    { key: 'showBytes', label: '显示字节数', type: FieldType.CHECKBOX }
  ],
  'stats.wordFrequency': [
    { key: 'topN', label: 'Top N', type: FieldType.NUMBER, placeholder: '10' }
  ],

  // 提取类
  'extract.regex': [
    { key: 'pattern', label: '正则表达式', type: FieldType.TEXT, placeholder: '如 \\d+' },
    { key: 'group', label: '捕获组', type: FieldType.NUMBER, placeholder: '0', enabled: (c) => notEmpty(c.pattern) },
    { key: 'ignoreCase', label: '忽略大小写', type: FieldType.CHECKBOX, enabled: (c) => notEmpty(c.pattern) }
  ],
  'extract.common': [
    { key: 'type', label: '提取类型', type: FieldType.SELECT, options: [
      { value: 'email', label: '邮箱' },
      { value: 'url', label: 'URL' },
      { value: 'phone', label: '手机号' }
    ] }
  ],

  // 格式化类
  'format.insertContent': [
    { key: 'position', label: '插入位置', type: FieldType.SELECT, options: [
      { value: 'lineStart', label: '行首' },
      { value: 'lineEnd', label: '行尾' },
      { value: 'beforeMatch', label: '匹配位置前' },
      { value: 'afterMatch', label: '匹配位置后' }
    ] },
    { key: 'pattern', label: '匹配正则', type: FieldType.TEXT, placeholder: 'beforeMatch/afterMatch 时使用', enabled: (c) => c.position === 'beforeMatch' || c.position === 'afterMatch' },
    { key: 'contentType', label: '内容类型', type: FieldType.SELECT, options: [
      { value: 'static', label: '静态文本' },
      { value: 'increment', label: '递增公式' }
    ] },
    { key: 'content', label: '插入内容', type: FieldType.TEXTAREA, placeholder: 'static 时使用', enabled: (c) => c.contentType === 'static' },
    { key: 'start', label: '起始值', type: FieldType.NUMBER, placeholder: 'increment 时使用', enabled: (c) => c.contentType === 'increment' },
    { key: 'step', label: '步长', type: FieldType.NUMBER, placeholder: 'increment 时使用', enabled: (c) => c.contentType === 'increment' },
    { key: 'pad', label: '补零位数', type: FieldType.NUMBER, placeholder: 'increment 时使用', enabled: (c) => c.contentType === 'increment' },
    { key: 'format', label: '格式模板', type: FieldType.TEXT, placeholder: 'increment 时使用，如 [{n}] 或 {n}. ', enabled: (c) => c.contentType === 'increment' }
  ],
  'format.wrapBlock': [
    { key: 'lang', label: '语言标识', type: FieldType.TEXT, placeholder: '如 javascript 或留空' }
  ]
}

// @Description: 获取操作的配置字段
// @param type 操作类型
// @return 字段定义数组
export function getConfigSchema(type) {
  return configSchemas[type] || []
}
