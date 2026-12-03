<template>
  <div class="container tools-page">
    <!-- 工具栏：分类切换 + 当前分类下的功能 -->
    <div class="toolbar">
      <div class="toolbar-left">
        <el-segmented v-model="activeCategory" :options="categoryOptions" />
      </div>
      <div class="toolbar-right">
        <el-radio-group v-model="activeFunction">
          <el-radio-button v-for="item in currentFunctions" :key="item.name" :value="item.name">
            {{ item.name }}
          </el-radio-button>
        </el-radio-group>
      </div>
    </div>

    <!-- 功能区 -->
    <div class="tool-card">
      <div class="tool-body">
        <Base64Tool v-if="activeFunction === 'Base64'" />
        <URLTool v-if="activeFunction === 'URL'" />
        <AsciiTable v-if="activeFunction === 'ASCII码表'" />
        <Fie_compare v-if="activeFunction === '文本对比'" />
        <HashFile v-if="activeFunction === '文件校验'" />
        <FileChecksum v-if="activeFunction === '校验值计算'" />
        <AesEncryptFile v-if="activeFunction === 'AES 加密'" />
        <TextProcessor v-if="activeFunction === '链式文本处理'" />
        <XmlConverter v-if="activeFunction === 'XML 转换'" />
        <EncodingConversion v-if="activeFunction === '进制转换'" />
        <RsaEncryptFile v-if="activeFunction === 'RSA 解密'" />
        <JsonEditor v-if="activeFunction === 'JSON 转换'" />
        <TimestampConverter v-if="activeFunction === '时间戳互转'" />

        <!-- 未选中或未实现 -->
        <el-empty v-if="!activeFunction" description="请选择工具" :image-size="90" />
        <el-empty v-else-if="!implementedFunctions.includes(activeFunction)" :image-size="90"
          :description="`功能「${activeFunction}」尚未实现`" />
      </div>
    </div>
  </div>
</template>

<script setup>
  import { ref, computed, watch, defineAsyncComponent } from 'vue'

  // 工具组件按需加载：每个工具单独成 chunk，避免首屏加载全部编辑器、对比与哈希库
  const Base64Tool = defineAsyncComponent(() => import('../components/toolsComponents/Base64Tools.vue'))
  const URLTool = defineAsyncComponent(() => import('../components/toolsComponents/UrlTools.vue'))
  const AsciiTable = defineAsyncComponent(() => import('../components/toolsComponents/AsciiTable.vue'))
  const Fie_compare = defineAsyncComponent(() => import('../components/toolsComponents/File_Compare.vue'))
  const HashFile = defineAsyncComponent(() => import('../components/toolsComponents/HashFile.vue'))
  const FileChecksum = defineAsyncComponent(() => import('../components/toolsComponents/FileChecksum.vue'))
  const AesEncryptFile = defineAsyncComponent(() => import('../components/toolsComponents/AesEncryptFile.vue'))
  const EncodingConversion = defineAsyncComponent(() => import('../components/toolsComponents/EncodingConversion.vue'))
  const JsonEditor = defineAsyncComponent(() => import('../components/toolsComponents/JsonEditor.vue'))
  const XmlConverter = defineAsyncComponent(() => import('../components/toolsComponents/XmlConverter.vue'))
  const TextProcessor = defineAsyncComponent(() => import('../components/toolsComponents/textProcessor/TextProcessor.vue'))
  const TimestampConverter = defineAsyncComponent(() => import('../components/toolsComponents/TimestampConverter.vue'))
  const RsaEncryptFile = defineAsyncComponent(() => import('../components/toolsComponents/RsaEncryptFile.vue'))

  // 工具分类及功能
  const categories = [
    {
      name: '编码/解码',
      functions: [{ name: 'Base64' }, { name: 'URL' }, { name: 'ASCII码表' }]
    },
    {
      name: '文本处理',
      functions: [{ name: '链式文本处理' }, { name: '文本对比' }]
    },
    {
      name: '转换',
      functions: [{ name: '进制转换' }, { name: 'JSON 转换' }, { name: 'XML 转换' }, { name: '时间戳互转' }]
    },
    {
      name: '校验',
      functions: [{ name: '校验值计算' }, { name: '文件校验' }]
    },
    {
      name: '加解密',
      functions: [{ name: 'AES 加密' }, { name: 'RSA 解密' }]
    }
  ]

  // 已有实现的工具，其余显示占位
  const implementedFunctions = [
    'Base64', 'URL', 'ASCII码表', '文本对比', '链式文本处理', '校验值计算', '文件校验',
    'AES 加密', 'RSA 解密', '进制转换', '时间戳互转', 'JSON 转换', 'XML 转换'
  ]

  const categoryOptions = categories.map((item) => item.name)
  const activeCategory = ref(categories[0].name)
  const activeFunction = ref(categories[0].functions[0].name)

  const currentFunctions = computed(() => {
    const category = categories.find((item) => item.name === activeCategory.value)
    return category ? category.functions : []
  })

  // 切换分类时默认选中该分类下第一个功能
  watch(activeCategory, () => {
    activeFunction.value = currentFunctions.value.length ? currentFunctions.value[0].name : ''
  })
</script>

<style scoped>
  .container {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 12px;
    height: 100%;
    padding: 12px 14px;
  }

  /* 工具栏 */
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
    padding: 10px 12px;
    background: var(--bg-container);
    border: 1px solid var(--border-color);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
  }

  .toolbar-left,
  .toolbar-right {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    min-width: 0;
  }

  /* 内容卡片 */
  .tool-card {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-container);
    border: 1px solid var(--border-color);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
  }

  .tool-body {
    flex: 1;
    min-height: 0;
    padding: 16px 18px;
    overflow: auto;
  }

  .tool-body::-webkit-scrollbar {
    width: 8px;
    height: 8px;
  }

  .tool-body::-webkit-scrollbar-thumb {
    background: var(--border-color);
    border-radius: 4px;
  }

  .tool-body::-webkit-scrollbar-thumb:hover {
    background: var(--text-muted);
  }

  /* 统一各工具内的标题样式 */
  .tool-body :deep(h1),
  .tool-body :deep(h2),
  .tool-body :deep(h3),
  .tool-body :deep(h4) {
    margin: 0 0 14px;
    padding-left: 10px;
    font-size: var(--font-size-base);
    font-weight: var(--font-weight-bold);
    line-height: 1.4;
    color: var(--text-main);
    border-left: 3px solid var(--color-primary);
  }

  /* 统一原生表单控件外观 */
  .tool-body :deep(textarea),
  .tool-body :deep(input[type='text']),
  .tool-body :deep(input[type='number']),
  .tool-body :deep(input[type='password']),
  .tool-body :deep(input[type='datetime-local']),
  .tool-body :deep(input:not([type])),
  .tool-body :deep(select) {
    box-sizing: border-box;
    padding: 8px 12px;
    font-family: inherit;
    font-size: 13px;
    color: var(--text-main);
    background: var(--bg-container);
    border: 1px solid var(--border-color);
    border-radius: var(--radius-md);
    outline: none;
    transition: border-color var(--transition-base), box-shadow var(--transition-base);
  }

  .tool-body :deep(textarea) {
    width: 100%;
    resize: vertical;
  }

  .tool-body :deep(textarea:focus),
  .tool-body :deep(input:focus),
  .tool-body :deep(select:focus) {
    border-color: var(--color-primary);
    box-shadow: 0 0 0 2px var(--color-primary-light);
  }

  /* 按钮只统一字体与圆角，保留各工具已有的语义配色 */
  .tool-body :deep(button) {
    font-family: inherit;
    border-radius: var(--radius-md);
    transition: background-color var(--transition-base), border-color var(--transition-base), color var(--transition-base);
  }

  .tool-body :deep(button:disabled) {
    cursor: not-allowed;
    opacity: 0.6;
  }

  @media (max-width: 900px) {
    .toolbar {
      flex-direction: column;
      align-items: stretch;
    }

    .tool-body {
      padding: 12px;
    }
  }
</style>
