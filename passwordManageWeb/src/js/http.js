import axios from 'axios';
import router from '@/router/index.js';
import { getServerAddress } from '@/js/getServerAddress.js';
import { notifyApiError } from '@/js/apiFeedback.js';

const serverAddress = getServerAddress();
const http = axios.create({
    baseURL: serverAddress,
    timeout: 10000,
    withCredentials: true,
    headers: {
        'X-Requested-With': 'XMLHttpRequest',
    },
});

// 全局响应拦截器：401 跳登录，其余错误统一提取后端 message 弹窗（同一错误只提示一次）
http.interceptors.response.use(
    response => response,
    async error => {
        const status = error?.response?.status;

        if (status === 401) {
            const { useAuthStore } = await import('@/store/auth.js');
            const authStore = useAuthStore();
            authStore.logout();
            if (error && typeof error === 'object') {
                error.__apiNotified = true;
                error.__apiMessage = '会话已过期，请重新登录';
            }
            router.push('/'); // 重定向到登录页
            return Promise.reject(error);
        }

        const fallback = status
            ? `请求失败（状态码：${status}）`
            : '网络异常，请检查网络或服务器状态';
        await notifyApiError(error, fallback);
        return Promise.reject(error);
    }
);

export default http;
