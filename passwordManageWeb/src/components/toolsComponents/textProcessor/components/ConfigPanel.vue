<template>
  <div class="config-panel">
    <div v-if="!step" class="no-step-selected">
      <span class="no-step-icon">👈</span>
      <span>请在处理链中选择一个操作</span>
    </div>
    <template v-else>
      <div class="config-header">
        <span class="config-icon">{{ opDef?.icon }}</span>
        <span class="config-title">{{ opDef?.name }}</span>
        <span class="config-desc">{{ opDef?.description }}</span>
      </div>
      <div class="config-body">
        <div v-for="field in schema" :key="field.key"
          :class="['config-group', { 'config-group-disabled': isFieldDisabled(field) }]">
          <label class="config-label">
            {{ field.label }}
          </label>
          <input v-if="field.type === 'text'"
            v-model="step.config[field.key]"
            type="text"
            class="form-input mono"
            :placeholder="field.placeholder"
            :disabled="isFieldDisabled(field)"
            @input="onConfigChange" />
          <input v-else-if="field.type === 'number'"
            v-model="step.config[field.key]"
            type="number"
            class="form-input"
            :placeholder="field.placeholder"
            :disabled="isFieldDisabled(field)"
            @input="onConfigChange" />
          <textarea v-else-if="field.type === 'textarea'"
            v-model="step.config[field.key]"
            class="form-input mono"
            :placeholder="field.placeholder"
            :disabled="isFieldDisabled(field)"
            @input="onConfigChange" />
          <label v-else-if="field.type === 'checkbox'"
            :class="['checkbox-label', { 'checkbox-label-disabled': isFieldDisabled(field) }]">
            <input v-model="step.config[field.key]"
              type="checkbox"
              :disabled="isFieldDisabled(field)"
              @change="onConfigChange" />
            <span>{{ field.checkboxLabel || field.label }}</span>
          </label>
          <select v-else-if="field.type === 'select'"
            v-model="step.config[field.key]"
            class="form-select"
            :disabled="isFieldDisabled(field)"
            @change="onConfigChange">
            <option v-for="opt in field.options" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
        </div>
      </div>
    </template>
  </div>
</template>

<script setup>
import { computed } from 'vue'
import { getOperation } from '../defs/index.js'
import { getConfigSchema } from '../configs/configSchemas.js'

const props = defineProps({
  step: { type: Object, default: null }
})

const emit = defineEmits(['config-change'])

// @Description: 当前步骤的操作定义
const opDef = computed(() => {
  if (!props.step) return null
  return getOperation(props.step.type)
})

// @Description: 当前步骤的配置字段 schema
const schema = computed(() => {
  if (!props.step) return []
  return getConfigSchema(props.step.type)
})

// @Description: 判断字段是否禁用（未用到的配置项）
// @param field 字段定义
// @return {boolean} 是否禁用
function isFieldDisabled(field) {
  if (!field.enabled) return false
  return !field.enabled(props.step.config)
}

// @Description: 配置变更回调
function onConfigChange() {
  emit('config-change', props.step)
}
</script>

<style scoped>
.config-panel {
  display: flex;
  flex-direction: column;
  gap: var(--space-sm);
  flex: 1;
  min-height: 0;
}

.config-header {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  padding: 8px 0;
  border-bottom: 1px solid var(--border-color-light);
  flex-shrink: 0;
}

.config-icon {
  font-size: 18px;
  flex-shrink: 0;
}

.config-title {
  font-weight: var(--font-weight-bold);
  color: var(--text-main);
  font-size: var(--font-size-base);
  font-family: 'Consolas', 'Monaco', monospace;
}

.config-desc {
  font-size: 11px;
  color: var(--text-muted);
  flex: 1;
}

.config-body {
  flex: 1;
  overflow-y: auto;
  padding-right: 4px;
}

.config-group {
  margin-bottom: var(--space-md);
}

.config-group-disabled {
  opacity: 0.5;
}

.config-label {
  display: block;
  margin-bottom: var(--space-xs);
  font-weight: var(--font-weight-medium);
  color: var(--text-main);
  font-size: var(--font-size-sm);
}

.form-input,
.form-select {
  width: 100%;
  padding: 6px 10px;
  border: 1.5px solid var(--border-color);
  border-radius: var(--radius-md);
  font-size: var(--font-size-base);
  background: var(--bg-container);
  color: var(--text-main);
  transition: border-color var(--transition-base);
}

.form-input.mono {
  font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
}

.form-input:focus,
.form-select:focus {
  border-color: var(--color-primary);
  box-shadow: 0 0 0 2px var(--color-primary-light);
  outline: none;
}

.form-input:disabled,
.form-select:disabled {
  background: var(--bg-muted);
  cursor: not-allowed;
  opacity: 0.6;
}

.checkbox-label {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  font-size: var(--font-size-base);
  color: var(--text-main);
  cursor: pointer;
}

.checkbox-label-disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.checkbox-label input[type="checkbox"] {
  width: 16px;
  height: 16px;
  cursor: pointer;
  accent-color: var(--color-primary);
}

.checkbox-label input[type="checkbox"]:disabled {
  cursor: not-allowed;
  opacity: 0.5;
}

.no-step-selected {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-sm);
  color: var(--text-muted);
  font-size: var(--font-size-sm);
}

.no-step-icon {
  font-size: 28px;
}
</style>
