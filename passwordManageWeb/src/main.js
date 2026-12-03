import '@/assets/styles/main.css'
import '@/assets/styles/auth.css'

import { createApp } from 'vue'
import App from '@/App.vue'
import router from '@/router'
import 'element-plus/dist/index.css'  // 导入 Element Plus 样式
import { createPinia } from 'pinia'
import { initTheme } from '@/utils/theme'
import '@/assets/styles/index.css'
import { messageDefaults, messageProps } from 'element-plus'

initTheme()

// 提示统一由 src/js/feedback.js 封装（右下角通知）。
// 这里保留 ElMessage 的默认时长兜底，防止以后有代码直接调用 ElMessage 时又变成 3 秒。
if (messageDefaults) {
    messageDefaults.duration = 1500
}
if (messageProps && messageProps.duration) {
    messageProps.duration.default = 1500
}

const app = createApp(App)
const pinia = createPinia()
app.use(pinia)
app.use(router).mount('#app')
