<template>
     <div class="xml-converter">
          <div class="tab-nav">
               <button :class="['tab-btn', { active: activeTab === 'format' }]"
                    @click="activeTab = 'format'">格式化/压缩</button>
               <button :class="['tab-btn', { active: activeTab === 'convert' }]" @click="activeTab = 'convert'">XML ↔
                    JSON</button>
          </div>

          <div v-if="activeTab === 'format'" class="panel">
               <div class="editor-wrap">
                    <CodeEditor ref="inputEditorRef" v-model="inputXml" language="xml" @validate="onInputValidate"
                         @change="onInputChange">
                         <template #toolbar-left>
                              <input type="file" accept=".xml" @change="handleFileUpload" ref="fileInput"
                                   style="display: none" />
                              <button @click="fileInput.click()" class="toolbar-btn toolbar-btn-primary">上传</button>
                              <button @click="loadSample" class="toolbar-btn">示例</button>
                              <button @click="clearAll" class="toolbar-btn toolbar-btn-danger">清空</button>
                              <span
                                   :class="['status-dot', isValid ? 'dot-ok' : hasInputContent ? 'dot-err' : 'dot-empty']">
                                   {{ statusText }}
                              </span>
                         </template>
                         <template #toolbar-right>
                              <button @click="downloadXml" class="toolbar-btn" :disabled="!hasInputContent">下载</button>
                         </template>
                    </CodeEditor>
               </div>
               <div class="stats-bar">
                    <span>字符数: {{ inputXml.length }}</span>
                    <span v-if="isValid">标签数: {{ tagCount }}</span>
                    <span v-if="isValid">属性数: {{ attrCount }}</span>
               </div>
          </div>

          <div v-if="activeTab === 'convert'" class="panel">
               <div class="editor-grid">
                    <div class="editor-pane">
                         <CodeEditor ref="convertInputRef" v-model="convertInput" :language="convertInputLang"
                              @change="onConvertInputChange">
                              <template #toolbar-left>
                                   <button @click="doXmlToJson" class="toolbar-btn" :disabled="!hasConvertContent">XML →
                                        JSON</button>
                                   <button @click="doJsonToXml" class="toolbar-btn" :disabled="!hasConvertContent">JSON
                                        → XML</button>
                              </template>
                         </CodeEditor>
                    </div>
                    <div class="editor-pane">
                         <CodeEditor :modelValue="convertResult" :language="convertResultLang" :readonly="true">
                              <template #toolbar-left>
                                   <button :class="['toolbar-btn', convertOutputMode === 'formatted' ? 'active' : '']"
                                        @click="switchConvertOutputMode('formatted')">格式化</button>
                                   <button :class="['toolbar-btn', convertOutputMode === 'compressed' ? 'active' : '']"
                                        @click="switchConvertOutputMode('compressed')">压缩</button>
                              </template>
                         </CodeEditor>
                    </div>
               </div>
               <div v-if="convertError" class="error-bar">{{ convertError }}</div>
          </div>

          <div v-if="toastMsg" class="toast">{{ toastMsg }}</div>
     </div>
</template>

<script setup>
     import { ref, computed } from 'vue'
     import CodeEditor from './CodeEditor.vue'

     const activeTab = ref('format')
     const toastMsg = ref('')
     const fileInput = ref(null)

     const inputEditorRef = ref(null)
     const inputXml = ref('')
     const errorMsg = ref('')
     const isValid = ref(false)
     const tagCount = ref(0)
     const attrCount = ref(0)

     const convertInputRef = ref(null)
     const convertInput = ref('')
     const convertResult = ref('')
     const convertError = ref('')
     const convertInputLang = ref('xml')
     const convertResultLang = ref('json')
     const convertOutputMode = ref('formatted')
     const convertJsonCache = ref(null)

     const hasInputContent = computed(() => inputXml.value.trim().length > 0)
     const hasConvertContent = computed(() => convertInput.value.trim().length > 0)

     const statusText = computed(() => {
          if (!hasInputContent.value) return '未输入'
          return isValid.value ? '格式正确' : '格式错误'
     })

     const onInputValidate = ({ valid, error }) => {
          isValid.value = valid
          errorMsg.value = error || ''
          tagCount.value = 0
          attrCount.value = 0
          if (valid) {
               countNodes(inputXml.value)
          }
     }

     const onInputChange = () => {
          if (isValid.value) {
               countNodes(inputXml.value)
          }
     }

     const countNodes = (xml) => {
          tagCount.value = 0
          attrCount.value = 0
          try {
               const parser = new DOMParser()
               const doc = parser.parseFromString(xml, 'application/xml')
               if (doc.querySelector('parsererror')) return
               const walk = (node) => {
                    if (!node || node.nodeType !== 1) return
                    tagCount.value++
                    if (node.attributes) attrCount.value += node.attributes.length
                    for (let i = 0; i < node.childNodes.length; i++) walk(node.childNodes[i])
               }
               walk(doc.documentElement)
          } catch { }
     }

     const downloadXml = () => {
          if (!inputXml.value) return
          const blob = new Blob([inputXml.value], { type: 'application/xml;charset=utf-8' })
          const url = URL.createObjectURL(blob)
          const a = document.createElement('a')
          a.href = url
          a.download = 'data.xml'
          document.body.appendChild(a)
          a.click()
          document.body.removeChild(a)
          URL.revokeObjectURL(url)
          showToast('已下载')
     }

     const handleFileUpload = (event) => {
          const file = event.target.files[0]
          if (!file) return
          const reader = new FileReader()
          reader.onload = (e) => {
               inputXml.value = e.target.result
               if (inputEditorRef.value) inputEditorRef.value.validate()
               showToast(`已加载: ${file.name}`)
          }
          reader.onerror = () => showToast('文件读取失败')
          reader.readAsText(file)
          event.target.value = ''
     }

     const loadSample = () => {
          inputXml.value = `<?xml version="1.0" encoding="UTF-8"?>
<bookstore>
  <book category="fiction">
    <title lang="en">Harry Potter</title>
    <author>J.K. Rowling</author>
    <year>2005</year>
    <price>29.99</price>
  </book>
  <book category="science">
    <title lang="en">A Brief History of Time</title>
    <author>Stephen Hawking</author>
    <year>1988</year>
    <price>19.99</price>
  </book>
</bookstore>`
          if (inputEditorRef.value) inputEditorRef.value.validate()
          showToast('已加载示例数据')
     }

     const clearAll = () => {
          inputXml.value = ''
          errorMsg.value = ''
          isValid.value = false
          tagCount.value = 0
          attrCount.value = 0
     }

     const xmlNodeToJson = (node) => {
          const result = {}

          if (node.attributes && node.attributes.length > 0) {
               result['@attributes'] = {}
               for (let i = 0; i < node.attributes.length; i++) {
                    const attr = node.attributes[i]
                    result['@attributes'][attr.nodeName] = attr.nodeValue
               }
          }

          if (node.childNodes && node.childNodes.length > 0) {
               let hasElementChild = false
               for (let i = 0; i < node.childNodes.length; i++) {
                    if (node.childNodes[i].nodeType === 1) { hasElementChild = true; break }
               }

               if (hasElementChild) {
                    for (let i = 0; i < node.childNodes.length; i++) {
                         const child = node.childNodes[i]
                         if (child.nodeType !== 1) continue
                         const childName = child.nodeName
                         const childJson = xmlNodeToJson(child)
                         if (result[childName] !== undefined) {
                              if (!Array.isArray(result[childName])) result[childName] = [result[childName]]
                              result[childName].push(childJson)
                         } else {
                              result[childName] = childJson
                         }
                    }
               } else {
                    const textContent = node.textContent.trim()
                    if (textContent) {
                         if (Object.keys(result).length === 0) return textContent
                         result['#text'] = textContent
                    }
               }
          }

          return Object.keys(result).length === 0 ? '' : result
     }

     const doXmlToJson = () => {
          convertError.value = ''
          convertResult.value = ''
          convertInputLang.value = 'xml'
          convertResultLang.value = 'json'
          convertJsonCache.value = null

          if (!convertInput.value.trim()) return

          try {
               const parser = new DOMParser()
               const doc = parser.parseFromString(convertInput.value, 'application/xml')
               const parseError = doc.querySelector('parsererror')
               if (parseError) {
                    convertError.value = 'XML格式错误: ' + parseError.textContent.substring(0, 150)
                    return
               }
               const rootName = doc.documentElement.nodeName
               const json = {}
               json[rootName] = xmlNodeToJson(doc.documentElement)
               convertJsonCache.value = json
               convertOutputMode.value = 'formatted'
               convertResult.value = JSON.stringify(json, null, 2)
          } catch (e) {
               convertError.value = '转换失败: ' + e.message
          }
     }

     const doJsonToXml = () => {
          convertError.value = ''
          convertResult.value = ''
          convertInputLang.value = 'json'
          convertResultLang.value = 'xml'
          convertJsonCache.value = null

          if (!convertInput.value.trim()) return

          try {
               const obj = JSON.parse(convertInput.value)
               convertJsonCache.value = obj
               const xmlStr = buildXmlFromObj(obj, '')
               convertOutputMode.value = 'formatted'
               convertResult.value = '<?xml version="1.0" encoding="UTF-8"?>\n' + xmlStr
          } catch (e) {
               convertError.value = '转换失败: ' + e.message
          }
     }

     const switchConvertOutputMode = (mode) => {
          convertOutputMode.value = mode
          if (!convertJsonCache.value) return

          if (convertResultLang.value === 'json') {
               convertResult.value = mode === 'formatted'
                    ? JSON.stringify(convertJsonCache.value, null, 2)
                    : JSON.stringify(convertJsonCache.value)
          } else {
               const xmlStr = buildXmlFromObj(convertJsonCache.value, '')
               convertResult.value = '<?xml version="1.0" encoding="UTF-8"?>\n' +
                    (mode === 'compressed' ? xmlStr.replace(/>\s+</g, '><').replace(/\n\s*/g, '').trim() : xmlStr)
          }
     }

     const buildXmlFromObj = (obj, indent) => {
          let xml = ''
          const pad = '  '

          for (const key in obj) {
               if (!obj.hasOwnProperty(key)) continue
               if (key === '@attributes' || key === '#text') continue

               const value = obj[key]

               if (Array.isArray(value)) {
                    value.forEach(item => {
                         xml += indent + '<' + key
                         let textContent = ''
                         let innerXml = ''

                         if (item && typeof item === 'object') {
                              if (item['@attributes']) {
                                   for (const attrKey in item['@attributes']) {
                                        if (item['@attributes'].hasOwnProperty(attrKey)) {
                                             xml += ` ${attrKey}="${escapeXml(item['@attributes'][attrKey])}"`
                                        }
                                   }
                              }
                              if (item['#text']) {
                                   textContent = item['#text']
                              } else {
                                   innerXml = buildXmlFromObj(item, indent + pad)
                              }
                         } else {
                              textContent = String(item)
                         }

                         if (innerXml) {
                              xml += '>\n' + innerXml + indent + '</' + key + '>\n'
                         } else if (textContent) {
                              xml += '>' + escapeXml(textContent) + '</' + key + '>\n'
                         } else {
                              xml += '/>\n'
                         }
                    })
               } else if (value && typeof value === 'object') {
                    xml += indent + '<' + key
                    let textContent = ''
                    let innerXml = ''

                    if (value['@attributes']) {
                         for (const attrKey in value['@attributes']) {
                              if (value['@attributes'].hasOwnProperty(attrKey)) {
                                   xml += ` ${attrKey}="${escapeXml(value['@attributes'][attrKey])}"`
                              }
                         }
                    }
                    if (value['#text']) {
                         textContent = value['#text']
                    } else {
                         innerXml = buildXmlFromObj(value, indent + pad)
                    }

                    if (innerXml) {
                         xml += '>\n' + innerXml + indent + '</' + key + '>\n'
                    } else if (textContent) {
                         xml += '>' + escapeXml(textContent) + '</' + key + '>\n'
                    } else {
                         xml += '/>\n'
                    }
               } else {
                    xml += indent + '<' + key + '>' + escapeXml(String(value)) + '</' + key + '>\n'
               }
          }

          return xml
     }

     const escapeXml = (str) => {
          return String(str)
               .replace(/&/g, '&amp;')
               .replace(/</g, '&lt;')
               .replace(/>/g, '&gt;')
               .replace(/"/g, '&quot;')
               .replace(/'/g, '&apos;')
     }

     const onConvertInputChange = () => {
          convertResult.value = ''
          convertError.value = ''
          convertJsonCache.value = null
     }

     const showToast = (msg) => {
          toastMsg.value = msg
          setTimeout(() => { toastMsg.value = '' }, 1500)
     }
</script>

<style scoped>
     .xml-converter {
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
          display: flex;
          flex-direction: column;
          overflow: hidden;
     }

     .editor-wrap {
          flex: 1;
          min-height: 0;
          overflow: hidden;
     }

     .editor-grid {
          flex: 1;
          display: grid;
          grid-template-columns: 1fr 1fr;
          gap: var(--space-sm);
          min-height: 0;
          overflow: hidden;
     }

     .editor-pane {
          display: flex;
          flex-direction: column;
          min-height: 0;
          overflow: hidden;
     }

     .editor-wrap :deep(.toolbar-btn),
     .editor-pane :deep(.toolbar-btn) {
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

     .editor-wrap :deep(.toolbar-btn:hover),
     .editor-pane :deep(.toolbar-btn:hover) {
          border-color: var(--color-primary);
          color: var(--color-primary);
          background: var(--color-primary-light);
     }

     .editor-wrap :deep(.toolbar-btn:disabled),
     .editor-pane :deep(.toolbar-btn:disabled) {
          opacity: 0.4;
          cursor: not-allowed;
     }

     .editor-wrap :deep(.toolbar-btn.active),
     .editor-pane :deep(.toolbar-btn.active) {
          background: var(--color-primary);
          color: var(--text-inverse);
          border-color: var(--color-primary);
     }

     .editor-wrap :deep(.toolbar-btn-primary),
     .editor-pane :deep(.toolbar-btn-primary) {
          background: var(--color-success);
          color: var(--text-inverse);
          border-color: var(--color-success);
     }

     .editor-wrap :deep(.toolbar-btn-primary:hover),
     .editor-pane :deep(.toolbar-btn-primary:hover) {
          background: var(--color-success-hover);
          border-color: var(--color-success-hover);
          color: var(--text-inverse);
     }

     .editor-wrap :deep(.toolbar-btn-danger),
     .editor-pane :deep(.toolbar-btn-danger) {
          background: var(--color-danger);
          color: var(--text-inverse);
          border-color: var(--color-danger);
     }

     .editor-wrap :deep(.toolbar-btn-danger:hover),
     .editor-pane :deep(.toolbar-btn-danger:hover) {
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

     .error-bar {
          padding: 10px 14px;
          background: rgba(248, 113, 113, 0.08);
          border: 1px solid var(--color-danger);
          border-left: 3px solid var(--color-danger);
          border-radius: var(--radius-md);
          color: var(--color-danger);
          font-size: var(--font-size-sm);
          margin-top: var(--space-sm);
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
          .editor-grid {
               grid-template-columns: 1fr;
          }
     }
</style>