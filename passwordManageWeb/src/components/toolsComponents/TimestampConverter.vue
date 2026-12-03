<template>
  <div class="timestamp-converter">
    <div class="tab-nav">
      <button :class="['tab-btn', { active: activeTab === 'ts2date' }]" @click="activeTab = 'ts2date'">时间戳 → 日期</button>
      <button :class="['tab-btn', { active: activeTab === 'date2ts' }]" @click="activeTab = 'date2ts'">日期 → 时间戳</button>
    </div>

    <div v-if="activeTab === 'ts2date'" class="panel">
      <div class="form-row">
        <div class="form-group flex-1">
          <label>输入时间戳</label>
          <div class="input-with-btn">
            <input v-model="tsInput" @input="ts2date" placeholder="请输入Unix时间戳（自动识别秒/毫秒精度）..." class="input" />
            <button @click="setNowTs" class="btn">当前时间戳</button>
          </div>
        </div>
      </div>
      <div class="form-row">
        <div class="form-group">
          <label>时间戳精度</label>
          <div class="radio-group">
            <label class="radio-label">
              <input type="radio" v-model="tsPrecision" value="s" @change="ts2date" /> 秒级 (10位)
            </label>
            <label class="radio-label">
              <input type="radio" v-model="tsPrecision" value="ms" @change="ts2date" /> 毫秒级 (13位)
            </label>
          </div>
        </div>
        <div class="form-group">
          <label>时区</label>
          <select v-model="tzOffset" @change="ts2date" class="select">
            <option v-for="tz in tzList" :key="tz.value" :value="tz.value">{{ tz.label }}</option>
          </select>
        </div>
      </div>

      <div class="live-clock">
        <span class="clock-label">当前时间戳</span>
        <span class="clock-value">{{ nowTs }}</span>
        <span class="clock-ms">{{ String(Date.now() % 1000).padStart(3, '0') }}</span>
      </div>

      <div v-if="tsError" class="error">{{ tsError }}</div>

      <div v-if="dateResult" class="result-block">
        <div class="result-item" v-for="(item, idx) in dateResult" :key="idx">
          <span class="result-label">{{ item.label }}</span>
          <span class="result-value">{{ item.value }}</span>
          <button @click="copy(item.value)" class="btn-copy">复制</button>
        </div>
      </div>
    </div>

    <div v-if="activeTab === 'date2ts'" class="panel">
      <div class="form-row">
        <div class="form-group flex-1">
          <label>选择日期时间</label>
          <div class="input-with-btn">
            <input type="datetime-local" v-model="dateInput" @input="date2ts" class="input" step="1" />
            <button @click="setNowDate" class="btn">当前时间</button>
          </div>
        </div>
      </div>
      <div class="form-row">
        <div class="form-group">
          <label>时区</label>
          <select v-model="tzOffset" @change="date2ts" class="select">
            <option v-for="tz in tzList" :key="tz.value" :value="tz.value">{{ tz.label }}</option>
          </select>
        </div>
      </div>

      <div v-if="dateError" class="error">{{ dateError }}</div>

      <div v-if="tsResult" class="result-block">
        <div class="result-item">
          <span class="result-label">秒级时间戳</span>
          <span class="result-value">{{ tsResult.sec }}</span>
          <button @click="copy(tsResult.sec)" class="btn-copy">复制</button>
        </div>
        <div class="result-item">
          <span class="result-label">毫秒级时间戳</span>
          <span class="result-value">{{ tsResult.ms }}</span>
          <button @click="copy(tsResult.ms)" class="btn-copy">复制</button>
        </div>
      </div>
    </div>

    <div v-if="toastMsg" class="toast">{{ toastMsg }}</div>
  </div>
</template>

<script setup>
  import { ref, onMounted, onUnmounted } from 'vue'

  const activeTab = ref('ts2date')
  const toastMsg = ref('')

  const tsInput = ref('')
  const tsPrecision = ref('s')
  const tsError = ref('')
  const dateResult = ref(null)

  const dateInput = ref('')
  const dateError = ref('')
  const tsResult = ref(null)

  const tzOffset = ref(8)
  const nowTs = ref(0)
  let timer = null

  const tzList = [
    { value: -12, label: 'UTC-12' },
    { value: -11, label: 'UTC-11' },
    { value: -10, label: 'UTC-10' },
    { value: -9, label: 'UTC-9' },
    { value: -8, label: 'UTC-8 (PST)' },
    { value: -7, label: 'UTC-7 (MST)' },
    { value: -6, label: 'UTC-6 (CST)' },
    { value: -5, label: 'UTC-5 (EST)' },
    { value: -4, label: 'UTC-4' },
    { value: -3, label: 'UTC-3' },
    { value: -2, label: 'UTC-2' },
    { value: -1, label: 'UTC-1' },
    { value: 0, label: 'UTC+0 (GMT)' },
    { value: 1, label: 'UTC+1 (CET)' },
    { value: 2, label: 'UTC+2' },
    { value: 3, label: 'UTC+3 (MSK)' },
    { value: 4, label: 'UTC+4' },
    { value: 5, label: 'UTC+5' },
    { value: 5.5, label: 'UTC+5:30 (IST)' },
    { value: 6, label: 'UTC+6' },
    { value: 7, label: 'UTC+7' },
    { value: 8, label: 'UTC+8 (CST)' },
    { value: 9, label: 'UTC+9 (JST)' },
    { value: 10, label: 'UTC+10' },
    { value: 11, label: 'UTC+11' },
    { value: 12, label: 'UTC+12' }
  ]

  const pad = (n) => String(n).padStart(2, '0')

  const getOffsetDate = (utcMs, offsetHours) => {
    return new Date(utcMs + offsetHours * 3600000)
  }

  const formatDate = (d) => {
    const y = d.getUTCFullYear()
    const M = pad(d.getUTCMonth() + 1)
    const dd = pad(d.getUTCDate())
    const h = pad(d.getUTCHours())
    const m = pad(d.getUTCMinutes())
    const s = pad(d.getUTCSeconds())
    return `${y}-${M}-${dd} ${h}:${m}:${s}`
  }

  const formatTzLabel = (offset) => {
    if (offset === 0) return 'UTC'
    const sign = offset > 0 ? '+' : ''
    if (offset % 1 !== 0) {
      const hours = Math.floor(Math.abs(offset))
      const mins = (Math.abs(offset) % 1) * 60
      return `UTC${sign}${offset < 0 ? '-' : ''}${hours}:${pad(mins)}`
    }
    return `UTC${sign}${offset}`
  }

  const detectPrecision = (tsStr) => {
    const len = tsStr.replace(/^-/, '').length
    return len >= 13 ? 'ms' : 's'
  }

  const ts2date = () => {
    tsError.value = ''
    dateResult.value = null

    const raw = tsInput.value.trim()
    if (!raw) return

    if (!/^-?\d+$/.test(raw)) {
      tsError.value = '请输入有效的整数时间戳'
      return
    }

    let tsMs
    const usePrecision = tsPrecision.value
    const num = Number(raw)

    if (usePrecision === 's') {
      tsMs = num * 1000
    } else {
      tsMs = num
    }

    const date = new Date(tsMs)
    if (isNaN(date.getTime())) {
      tsError.value = '无效的时间戳'
      return
    }

    const autoPrecision = detectPrecision(raw)
    const utcMs = date.getTime()
    const d = getOffsetDate(utcMs, tzOffset.value)
    const tzLabel = formatTzLabel(tzOffset.value)
    const utcDate = new Date(utcMs)

    dateResult.value = [
      { label: '标准格式', value: formatDate(d) + ' ' + tzLabel },
      { label: '中文格式', value: `${d.getUTCFullYear()}年${pad(d.getUTCMonth() + 1)}月${pad(d.getUTCDate())}日 ${pad(d.getUTCHours())}时${pad(d.getUTCMinutes())}分${pad(d.getUTCSeconds())}秒` },
      { label: 'ISO 8601', value: `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}T${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}${tzOffset.value >= 0 ? '+' : ''}${tzOffset.value % 1 === 0 ? tzOffset.value : tzOffset.value.toFixed(1)}` },
      { label: 'UTC时间', value: formatDate(utcDate) + ' UTC' },
      { label: '秒级时间戳', value: String(Math.floor(utcMs / 1000)) },
      { label: '毫秒级时间戳', value: String(utcMs) },
      { label: '自动识别', value: autoPrecision === 'ms' ? '毫秒级 (13位)' : '秒级 (10位)' },
      { label: '相对时间', value: getRelativeTime(utcMs) }
    ]
  }

  const getRelativeTime = (targetMs) => {
    const diff = Date.now() - targetMs
    const abs = Math.abs(diff)
    const suffix = diff > 0 ? '前' : '后'

    if (abs < 60000) return '刚刚'
    if (abs < 3600000) return Math.floor(abs / 60000) + '分钟' + suffix
    if (abs < 86400000) return Math.floor(abs / 3600000) + '小时' + suffix
    if (abs < 2592000000) return Math.floor(abs / 86400000) + '天' + suffix
    if (abs < 31536000000) return Math.floor(abs / 2592000000) + '个月' + suffix
    return Math.floor(abs / 31536000000) + '年' + suffix
  }

  const date2ts = () => {
    dateError.value = ''
    tsResult.value = null

    if (!dateInput.value) return

    const localDate = new Date(dateInput.value)
    if (isNaN(localDate.getTime())) {
      dateError.value = '无效的日期时间'
      return
    }

    const browserOffsetMin = localDate.getTimezoneOffset()
    const targetOffsetMin = -tzOffset.value * 60
    const diff = (targetOffsetMin - browserOffsetMin) * 60000
    const utcMs = localDate.getTime() + diff

    const sec = Math.floor(utcMs / 1000)
    const ms = utcMs

    tsResult.value = {
      sec: String(sec),
      ms: String(ms)
    }
  }

  const setNowTs = () => {
    const now = Date.now()
    tsInput.value = tsPrecision.value === 's' ? String(Math.floor(now / 1000)) : String(now)
    ts2date()
  }

  const setNowDate = () => {
    const now = Date.now()
    const d = getOffsetDate(now, tzOffset.value)
    dateInput.value = `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}T${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`
    date2ts()
  }

  const copy = async (text) => {
    try {
      await navigator.clipboard.writeText(text)
      toastMsg.value = '已复制'
      setTimeout(() => { toastMsg.value = '' }, 1500)
    } catch {
      const ta = document.createElement('textarea')
      ta.value = text
      ta.style.position = 'fixed'
      ta.style.left = '-9999px'
      document.body.appendChild(ta)
      ta.select()
      document.execCommand('copy')
      document.body.removeChild(ta)
      toastMsg.value = '已复制'
      setTimeout(() => { toastMsg.value = '' }, 1500)
    }
  }

  onMounted(() => {
    nowTs.value = Math.floor(Date.now() / 1000)
    timer = setInterval(() => {
      nowTs.value = Math.floor(Date.now() / 1000)
    }, 1000)
  })

  onUnmounted(() => {
    if (timer) clearInterval(timer)
  })
</script>

<style scoped>
  .timestamp-converter {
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
    overflow-y: auto;
    padding: 0 2px;
  }

  .form-row {
    display: flex;
    gap: var(--space-md);
    align-items: flex-end;
    margin-bottom: var(--space-md);
  }

  .form-group {
    display: flex;
    flex-direction: column;
    gap: var(--space-xs);
  }

  .form-group label {
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    color: var(--text-secondary);
    letter-spacing: 0.3px;
  }

  .flex-1 {
    flex: 1;
  }

  .input-with-btn {
    display: flex;
    gap: var(--space-sm);
  }

  .input-with-btn .input {
    flex: 1;
  }

  .input,
  .select {
    padding: 10px 14px;
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    background: var(--bg-container);
    color: var(--text-main);
    font-size: var(--font-size-base);
    transition: all var(--transition-base);
  }

  .input:hover,
  .select:hover {
    border-color: var(--border-color-strong, var(--border-color));
  }

  .input:focus,
  .select:focus {
    outline: none;
    border-color: var(--color-primary);
    box-shadow: 0 0 0 3px var(--color-primary-light);
  }

  .btn {
    padding: 10px 16px;
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    background: var(--bg-container);
    color: var(--text-main);
    cursor: pointer;
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    white-space: nowrap;
    transition: all var(--transition-base);
  }

  .btn:hover {
    background: var(--bg-hover);
    border-color: var(--color-primary);
    color: var(--color-primary);
    transform: translateY(-1px);
    box-shadow: var(--shadow-sm);
  }

  .btn:active {
    transform: translateY(0);
  }

  .radio-group {
    display: flex;
    gap: var(--space-lg);
    margin-top: var(--space-xs);
  }

  .radio-label {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--font-size-sm);
    color: var(--text-main);
    cursor: pointer;
    padding: 6px 12px;
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    transition: all var(--transition-base);
  }

  .radio-label:hover {
    border-color: var(--color-primary);
    color: var(--color-primary);
  }

  .radio-label input[type="radio"] {
    accent-color: var(--color-primary);
  }

  .error {
    padding: 12px 16px;
    background: rgba(248, 113, 113, 0.08);
    border: 1px solid var(--color-danger);
    border-left: 3px solid var(--color-danger);
    border-radius: var(--radius-md);
    color: var(--color-danger);
    font-size: var(--font-size-sm);
    margin-bottom: var(--space-md);
    animation: shake 0.3s ease;
  }

  .live-clock {
    display: flex;
    align-items: center;
    gap: var(--space-sm);
    padding: 10px 16px;
    background: var(--bg-muted);
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-md);
    margin-bottom: var(--space-md);
    font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
  }

  .clock-label {
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-bold);
    color: var(--color-primary);
    padding: 2px 8px;
    background: var(--color-primary-light);
    border-radius: var(--radius-sm);
    white-space: nowrap;
  }

  .clock-value {
    font-size: var(--font-size-base);
    font-weight: var(--font-weight-bold);
    color: var(--text-main);
    letter-spacing: 0.5px;
  }

  .clock-ms {
    font-size: var(--font-size-sm);
    color: var(--text-muted);
    opacity: 0.7;
  }

  @keyframes shake {

    0%,
    100% {
      transform: translateX(0);
    }

    25% {
      transform: translateX(-4px);
    }

    75% {
      transform: translateX(4px);
    }
  }

  .result-block {
    background: var(--bg-container);
    border: 1.5px solid var(--border-color);
    border-radius: var(--radius-lg);
    overflow: hidden;
    box-shadow: var(--shadow-sm);
  }

  .result-item {
    display: flex;
    align-items: center;
    gap: var(--space-sm);
    padding: 14px 16px;
    border-bottom: 1px solid var(--border-color-light);
    transition: background var(--transition-base);
  }

  .result-item:hover {
    background: var(--bg-hover);
  }

  .result-item:last-child {
    border-bottom: none;
  }

  .result-label {
    font-weight: var(--font-weight-bold);
    font-size: var(--font-size-sm);
    color: var(--color-primary);
    min-width: 90px;
    padding: 3px 10px;
    background: var(--color-primary-light);
    border-radius: var(--radius-sm);
    text-align: center;
  }

  .result-value {
    flex: 1;
    font-family: 'Consolas', 'Monaco', 'Courier New', monospace;
    font-size: var(--font-size-base);
    color: var(--text-main);
    word-break: break-all;
    font-weight: var(--font-weight-medium);
  }

  .btn-copy {
    padding: 5px 14px;
    background: var(--color-primary);
    color: var(--text-inverse);
    border: none;
    border-radius: var(--radius-sm);
    cursor: pointer;
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    transition: all var(--transition-base);
  }

  .btn-copy:hover {
    background: var(--color-primary-hover);
    transform: translateY(-1px);
    box-shadow: var(--shadow-sm);
  }

  .btn-copy:active {
    transform: translateY(0);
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
</style>