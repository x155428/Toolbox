<template>
  <div ref="rootRef" class="text-compare" @dragover.prevent @drop.prevent="onDrop">
    <header class="compare-header">
      <div class="header-title">
        <span class="title">文本对比</span>
        <span class="stat stat-add"><i class="swatch"></i>+{{ summary.a }}</span>
        <span class="stat stat-remove"><i class="swatch"></i>-{{ summary.d }}</span>
        <span class="stat stat-modify"><i class="swatch"></i>~{{ summary.c }}</span>
      </div>
      <div class="header-actions">
        <el-button-group>
          <el-button size="small" :disabled="!summary.numChanges" @click="scrollToPrev">上一处</el-button>
          <el-button size="small" :disabled="!summary.numChanges" @click="scrollToNext">下一处</el-button>
        </el-button-group>
        <el-button size="small" :type="charLevel ? 'primary' : undefined" @click="toggleCharLevel">字符级</el-button>
        <el-button size="small" :type="ignoreWhitespace ? 'primary' : undefined" @click="toggleIgnoreWhitespace">忽略空白</el-button>
        <el-button size="small" :type="wrapLines ? 'primary' : undefined" @click="toggleWrapLines">换行</el-button>
        <el-button size="small" @click="swapText">交换</el-button>
        <el-dropdown trigger="click" @command="handleMoreCommand">
          <el-button size="small">更多 ▾</el-button>
          <template #dropdown>
            <el-dropdown-menu>
              <el-dropdown-item command="merge-current-lhs" :disabled="!summary.numChanges">当前差异 A → B</el-dropdown-item>
              <el-dropdown-item command="merge-current-rhs" :disabled="!summary.numChanges">当前差异 B → A</el-dropdown-item>
              <el-dropdown-item command="merge-lhs">整文采用 A</el-dropdown-item>
              <el-dropdown-item command="merge-rhs">整文采用 B</el-dropdown-item>
              <el-dropdown-item divided command="copy-lhs">复制 A</el-dropdown-item>
              <el-dropdown-item command="copy-rhs">复制 B</el-dropdown-item>
              <el-dropdown-item command="sample">载入示例</el-dropdown-item>
              <el-dropdown-item divided command="clear">清空全部</el-dropdown-item>
            </el-dropdown-menu>
          </template>
        </el-dropdown>
      </div>
    </header>

    <div class="pane-bar">
      <div class="pane-label pane-label--left">
        <span class="dot"></span>
        <span>原始文本 A</span>
        <input ref="leftFileInput" type="file" accept=".txt,.log,.json,.xml,.md,.csv,.js,.ts,.vue,.rs,.toml" @change="onFileChange($event, 'lhs')" hidden />
        <button class="pane-action" @click="leftFileInput?.click()">上传</button>
        <button class="pane-action" :disabled="!summary.lhsLength" @click="clearSide('lhs')">清空</button>
      </div>
      <div class="pane-label pane-label--right">
        <span class="dot"></span>
        <span>修改后 B</span>
        <input ref="rightFileInput" type="file" accept=".txt,.log,.json,.xml,.md,.csv,.js,.ts,.vue,.rs,.toml" @change="onFileChange($event, 'rhs')" hidden />
        <button class="pane-action" @click="rightFileInput?.click()">上传</button>
        <button class="pane-action" :disabled="!summary.rhsLength" @click="clearSide('rhs')">清空</button>
      </div>
    </div>

    <div ref="mergelyContainer" class="mergely-host"></div>

    <footer class="compare-footer">
      <span>共 {{ summary.numChanges }} 处差异 · 左侧 {{ summary.lhsLength }} 字符 · 右侧 {{ summary.rhsLength }} 字符</span>
      <span>双侧同步滚动 · 编辑时实时对比</span>
    </footer>
  </div>
</template>

<script setup>
import { ref, onMounted, onBeforeUnmount, nextTick } from 'vue';
import Mergely from 'mergely';
import 'mergely/lib/mergely.css';
import 'codemirror/lib/codemirror.css';
import 'codemirror/mode/javascript/javascript.js';

const rootRef = ref(null);
const mergelyContainer = ref(null);
const leftFileInput = ref(null);
const rightFileInput = ref(null);
let mergelyInstance = null;

const charLevel = ref(true);
const ignoreWhitespace = ref(false);
const wrapLines = ref(true);
const summary = ref({ a: 0, c: 0, d: 0, lhsLength: 0, rhsLength: 0, numChanges: 0 });

const sampleLeft = `{
  "name": "toolbox",
  "version": "1.0.0",
  "enabled": true,
  "tags": ["demo", "rust"]
}`;
const sampleRight = `{
  "name": "toolbox",
  "version": "1.1.0",
  "enabled": false,
  "tags": ["demo", "vue"],
  "note": "new field"
}`;

const refreshSummary = () => {
  if (!mergelyInstance || typeof mergelyInstance.summary !== 'function') return;
  const next = mergelyInstance.summary();
  summary.value = {
    a: next.a || 0,
    c: next.c || 0,
    d: next.d || 0,
    lhsLength: next.lhsLength || 0,
    rhsLength: next.rhsLength || 0,
    numChanges: next.numChanges || 0,
  };
};

const calcEditorHeight = () => {
  const root = rootRef.value;
  const host = mergelyContainer.value;
  if (!root || !host) return;
  const header = root.querySelector('.compare-header');
  const paneBar = root.querySelector('.pane-bar');
  const footer = root.querySelector('.compare-footer');
  const used = (header?.offsetHeight || 0) + (paneBar?.offsetHeight || 0) + (footer?.offsetHeight || 0);
  host.style.height = `${Math.max(240, root.clientHeight - used)}px`;
};

const onWindowResize = () => {
  calcEditorHeight();
  mergelyInstance?.resize();
};

const applyOptions = () => {
  if (!mergelyInstance) return;
  mergelyInstance.options({
    lcs: charLevel.value,
    line_numbers: true,
    wrap_lines: wrapLines.value,
    ignorews: ignoreWhitespace.value,
  });
  mergelyInstance.resize();
};

const toggleCharLevel = () => {
  charLevel.value = !charLevel.value;
  applyOptions();
};
const toggleIgnoreWhitespace = () => {
  ignoreWhitespace.value = !ignoreWhitespace.value;
  applyOptions();
};
const toggleWrapLines = () => {
  wrapLines.value = !wrapLines.value;
  applyOptions();
};

const scrollToPrev = () => mergelyInstance?.scrollToDiff('prev');
const scrollToNext = () => mergelyInstance?.scrollToDiff('next');
const mergeCurrent = (side) => mergelyInstance?.mergeCurrentChange(side);
const mergeWhole = (side) => mergelyInstance?.merge(side);

const swapText = () => {
  mergelyInstance?.swap();
  refreshSummary();
};

const clearSide = (side) => {
  mergelyInstance?.clear(side);
  refreshSummary();
};

const clearAll = () => {
  clearSide('lhs');
  clearSide('rhs');
};

const loadSample = () => {
  mergelyInstance?.lhs(sampleLeft);
  mergelyInstance?.rhs(sampleRight);
  refreshSummary();
};

const setSideText = async (side, text) => {
  if (!mergelyInstance) return;
  if (side === 'lhs') mergelyInstance.lhs(text);
  else mergelyInstance.rhs(text);
  await nextTick();
  refreshSummary();
};

const onFileChange = async (event, side) => {
  const file = event.target.files?.[0];
  if (!file) return;
  await setSideText(side, await file.text());
  event.target.value = '';
};

const onDrop = async (event) => {
  const file = event.dataTransfer?.files?.[0];
  if (!file) return;
  const rect = event.currentTarget.getBoundingClientRect();
  const side = event.clientX - rect.left < rect.width / 2 ? 'lhs' : 'rhs';
  await setSideText(side, await file.text());
};

const copySide = async (side) => {
  const value = mergelyInstance?.get(side) || '';
  if (!value) return;
  try {
    await navigator.clipboard.writeText(value);
  } catch {
    const textarea = document.createElement('textarea');
    textarea.value = value;
    document.body.appendChild(textarea);
    textarea.select();
    document.execCommand('copy');
    document.body.removeChild(textarea);
  }
};

const handleMoreCommand = (command) => {
  if (command === 'merge-current-lhs') mergeCurrent('lhs');
  else if (command === 'merge-current-rhs') mergeCurrent('rhs');
  else if (command === 'merge-lhs') mergeWhole('lhs');
  else if (command === 'merge-rhs') mergeWhole('rhs');
  else if (command === 'copy-lhs') copySide('lhs');
  else if (command === 'copy-rhs') copySide('rhs');
  else if (command === 'sample') loadSample();
  else if (command === 'clear') clearAll();
};

onMounted(async () => {
  await nextTick();
  calcEditorHeight();
  await nextTick();

  if (!mergelyContainer.value) return;

  mergelyInstance = new Mergely(mergelyContainer.value, {
    lhs: sampleLeft,
    rhs: sampleRight,
    sidebar: true,
    ignorews: false,
    license: 'lgpl-separate-notice',
    wrap_lines: true,
    line_numbers: true,
    lcs: true,
    viewport: true,
    cmsettings: { mode: 'text/plain', readOnly: false },
  });
  mergelyInstance.on('updated', refreshSummary);
  refreshSummary();
  window.addEventListener('resize', onWindowResize);
});

onBeforeUnmount(() => {
  window.removeEventListener('resize', onWindowResize);
  mergelyInstance?.unbind();
  mergelyInstance = null;
});
</script>

<style scoped>
.text-compare {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

.compare-header {
  flex: 0 0 auto;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border-color-light);
  background: var(--bg-muted);
}

.header-title,
.header-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.title {
  margin-right: 4px;
  font-size: 14px;
  font-weight: var(--font-weight-bold);
  color: var(--text-main);
}

.stat {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
}

.swatch {
  width: 8px;
  height: 8px;
  border-radius: 2px;
  display: inline-block;
}

.stat-add {
  color: var(--color-success-active);
  background: rgba(74, 222, 128, 0.14);
}

.stat-add .swatch {
  background: #4ade80;
}

.stat-remove {
  color: var(--color-danger-active);
  background: rgba(248, 113, 113, 0.14);
}

.stat-remove .swatch {
  background: #f87171;
}

.stat-modify {
  color: var(--color-warning-active);
  background: rgba(251, 191, 36, 0.16);
}

.stat-modify .swatch {
  background: #fbbf24;
}

.pane-bar {
  flex: 0 0 auto;
  display: grid;
  grid-template-columns: 1fr 1fr;
  border-bottom: 1px solid var(--border-color-light);
  background: var(--bg-container);
}

.pane-label {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 14px;
  font-size: 12px;
  font-weight: var(--font-weight-medium);
  color: var(--text-secondary);
}

.pane-label--right {
  border-left: 1px solid var(--border-color-light);
}

.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
}

.pane-label--left .dot {
  background: var(--color-primary);
}

.pane-label--right .dot {
  background: var(--color-success);
}

.pane-action {
  padding: 2px 6px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--color-primary);
  font-size: 12px;
  cursor: pointer;
}

.pane-action:hover:not(:disabled) {
  background: var(--bg-muted);
}

.pane-action:disabled {
  color: var(--text-muted);
  cursor: not-allowed;
}

.mergely-host {
  flex: 0 0 auto;
  width: 100%;
  margin: 0;
  padding: 0;
  overflow: hidden;
}

.compare-footer {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 7px 14px;
  border-top: 1px solid var(--border-color-light);
  background: var(--bg-muted);
  font-size: 12px;
  color: var(--text-muted);
}

:deep(.mergely-editor),
:deep(.mergely-container),
:deep(.mergely-column),
:deep(.CodeMirror) {
  width: 100% !important;
  height: 100% !important;
  overflow: hidden !important;
}

:deep(.CodeMirror) {
  font-size: 13px;
  line-height: 18px;
}

:deep(.CodeMirror-scroll) {
  overflow: auto !important;
  height: 100% !important;
}

:deep(.mergely-column textarea) {
  height: 100% !important;
}

/* 让 Mergely 的实际差异色与顶部统计色块一致 */
:deep(.mergely-editor .mergely.rhs.a.CodeMirror-linebackground) {
  background-color: rgba(74, 222, 128, 0.18) !important;
  border-color: rgba(34, 197, 94, 0.55) !important;
}

:deep(.mergely-editor .mergely.lhs.d.CodeMirror-linebackground) {
  background-color: rgba(248, 113, 113, 0.18) !important;
  border-color: rgba(239, 68, 68, 0.55) !important;
}

:deep(.mergely-editor .mergely.c.CodeMirror-linebackground) {
  background-color: rgba(251, 191, 36, 0.16) !important;
  border-color: rgba(245, 158, 11, 0.5) !important;
}

:deep(.mergely-editor .mergely.current.lhs.CodeMirror-linebackground),
:deep(.mergely-editor .mergely.current.rhs.CodeMirror-linebackground) {
  border-color: var(--color-primary) !important;
}

:deep(.mergely-editor .mergely.ch.ind.lhs),
:deep(.mergely-editor .mergely.ch.d.lhs) {
  color: #dc2626 !important;
}

:deep(.mergely-editor .mergely.ch.ina.rhs) {
  color: #16a34a !important;
}

@media (max-width: 900px) {
  .pane-bar {
    grid-template-columns: 1fr;
  }

  .pane-label--right {
    border-left: none;
    border-top: 1px solid var(--border-color-light);
  }

  .compare-footer {
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
  }
}
</style>
