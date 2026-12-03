import { fileURLToPath, URL } from 'node:url'
import AutoImport from 'unplugin-auto-import/vite'
import Components from 'unplugin-vue-components/vite'
import { ElementPlusResolver } from 'unplugin-vue-components/resolvers'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import fs from 'fs';
import os from 'os';
import path from 'path';
import { lazyImport, VxeResolver } from 'vite-plugin-lazy-import'

const sslDir = process.env.VITE_SSL_DIR || path.join(os.homedir(), 'Desktop', 'ssl证书链')
const sslKeyPath = process.env.VITE_SSL_KEY || path.join(sslDir, 'server.key')
const sslCertPath = process.env.VITE_SSL_CERT || path.join(sslDir, 'server.crt')
const httpsConfig =
  fs.existsSync(sslKeyPath) && fs.existsSync(sslCertPath)
    ? {
        key: fs.readFileSync(sslKeyPath),
        cert: fs.readFileSync(sslCertPath),
      }
    : undefined

if (!httpsConfig) {
  console.warn(`[vite] 未找到 SSL 证书，开发服务器将使用 HTTP：${sslDir}`)
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [
    vue(),
    AutoImport({
      resolvers: [ElementPlusResolver()],
    }),
    Components({
      resolvers: [ElementPlusResolver()],
    }),
    lazyImport({
      resolvers: [
        VxeResolver({
          libraryName: 'vxe-pc-ui'
        }),
        VxeResolver({
          libraryName: 'vxe-table'
        })
      ]
    }),
  ],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url))
    },
  },
  server: {
    https: httpsConfig,
    host: process.env.VITE_DEV_HOST || 'xiaoyudemo.com', // 配置为 0.0.0.0 或特定的域名或IP，默认是 localhost
    port: 8889, // 设置端口
    // 如果需要配置代理
    proxy: {
      '/api': 'http://localhost:4000', // 代理请求
    },
  },
  build: {
    target: 'es2017',
    sourcemap: false,
    minify: 'terser',
    chunkSizeWarningLimit: 600,
    terserOptions: {
      format: {
        comments: false
      },
      compress: {
        drop_console: true,
        drop_debugger: true
      }
    },
    rollupOptions: {
      output: {
        // 只固定框架内核，其余交给 Rollup 按异步边界自动分包，
        // 避免把懒加载页面才用到的库（vxe-table、codemirror、xlsx、hash-wasm）并进首屏
        manualChunks(id) {
          const file = id.replace(/\\/g, '/')
          if (!file.includes('/node_modules/')) return
          if (/\/(@vue|vue|vue-router|pinia)\//.test(file)) return 'vue'
        }
      }
    }
  }
})






