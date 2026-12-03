// 封装后端 API 请求的 axios 实例
// baseURL 为空则请求当前页面同源地址；vite dev 时会由 devServer proxy 转发。

import axios from 'axios';
const httpTest = axios.create({
     baseURL: '',                    // 生产环境同源，开发时由 vite.config.js proxy 转发
     timeout: 10000,
     withCredentials: true,
     headers: {
          'X-Requested-With': 'XMLHttpRequest',
     },
});

export default httpTest
