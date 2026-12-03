<template>
  <div class="operation-library">
    <div class="library-header">
      <input v-model="searchKeyword"
        type="text"
        class="search-input"
        placeholder="搜索操作..." />
    </div>
    <div class="library-body">
      <div v-for="cat in filteredCategories" :key="cat.key" class="category-group">
        <div class="category-title" @click="toggleCategory(cat.key)">
          <span class="category-icon">{{ cat.icon }}</span>
          <span class="category-name">{{ cat.name }}</span>
          <span class="category-count">{{ cat.operations.length }}</span>
          <span class="category-arrow">{{ isExpanded(cat.key) ? '▼' : '▶' }}</span>
        </div>
        <div v-if="isExpanded(cat.key)" class="category-ops">
          <div v-for="op in cat.operations" :key="op.type"
            class="op-item"
            draggable="true"
            @dragstart="onDragStart($event, op.type)"
            @click="onAddOp(op.type)">
            <span class="op-icon">{{ op.icon }}</span>
            <span class="op-name">{{ op.name }}</span>
            <span class="op-desc">{{ op.description }}</span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup>
import { ref, computed } from 'vue'
import { getCategories } from '../defs/index.js'

const emit = defineEmits(['add-op', 'drag-op'])

// @Description: 搜索关键词
const searchKeyword = ref('')
// @Description: 展开的分类
const expandedCategories = ref(new Set())

// @Description: 获取分类列表
const categories = getCategories()

// @Description: 过滤后的分类（支持搜索）
const filteredCategories = computed(() => {
  if (!searchKeyword.value) return categories
  const kw = searchKeyword.value.toLowerCase()
  return categories
    .map(cat => ({
      ...cat,
      operations: cat.operations.filter(op =>
        op.name.toLowerCase().includes(kw) ||
        op.description.toLowerCase().includes(kw) ||
        op.type.toLowerCase().includes(kw))
    }))
    .filter(cat => cat.operations.length > 0)
})

// @Description: 切换分类展开状态
function toggleCategory(key) {
  const set = new Set(expandedCategories.value)
  if (set.has(key)) set.delete(key)
  else set.add(key)
  expandedCategories.value = set
}

// @Description: 判断分类是否展开
function isExpanded(key) {
  return expandedCategories.value.has(key)
}

// @Description: 点击添加操作
function onAddOp(type) {
  emit('add-op', type)
}

// @Description: 拖拽开始
function onDragStart(e, type) {
  e.dataTransfer.effectAllowed = 'copy'
  emit('drag-op', type)
}

// 默认展开所有分类
categories.forEach(cat => expandedCategories.value.add(cat.key))
</script>

<style scoped>
.operation-library {
  display: flex;
  flex-direction: column;
  height: 100%;
  overflow: hidden;
}

.library-header {
  padding: var(--space-sm);
  border-bottom: 1px solid var(--border-color-light);
  flex-shrink: 0;
}

.search-input {
  width: 100%;
  padding: 6px 10px;
  border: 1.5px solid var(--border-color);
  border-radius: var(--radius-md);
  font-size: var(--font-size-sm);
  background: var(--bg-container);
  color: var(--text-main);
}

.search-input:focus {
  border-color: var(--color-primary);
  outline: none;
}

.library-body {
  flex: 1;
  overflow-y: auto;
  padding: var(--space-sm);
}

.category-group {
  margin-bottom: var(--space-md);
}

.category-title {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  padding: 6px 8px;
  cursor: pointer;
  border-radius: var(--radius-md);
  user-select: none;
  transition: background var(--transition-base);
}

.category-title:hover {
  background: var(--bg-hover);
}

.category-icon {
  font-size: 14px;
}

.category-name {
  font-weight: var(--font-weight-bold);
  color: var(--text-main);
  font-size: var(--font-size-sm);
}

.category-count {
  font-size: 10px;
  padding: 0 6px;
  background: var(--bg-muted);
  border-radius: var(--radius-sm);
  color: var(--text-muted);
}

.category-arrow {
  margin-left: auto;
  font-size: 10px;
  color: var(--text-muted);
}

.category-ops {
  margin-top: var(--space-xs);
  padding-left: var(--space-sm);
}

.op-item {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  padding: 6px 8px;
  border-radius: var(--radius-md);
  cursor: grab;
  user-select: none;
  transition: all var(--transition-base);
  border: 1px solid transparent;
}

.op-item:hover {
  background: var(--color-primary-light);
  border-color: var(--color-primary);
}

.op-item:active {
  cursor: grabbing;
}

.op-icon {
  font-size: 14px;
  flex-shrink: 0;
}

.op-name {
  font-weight: var(--font-weight-bold);
  color: var(--text-main);
  font-size: 11px;
  font-family: 'Consolas', 'Monaco', monospace;
  flex-shrink: 0;
}

.op-desc {
  font-size: 10px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
