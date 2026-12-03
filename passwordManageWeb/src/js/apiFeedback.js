import { showError } from '@/js/feedback.js';

const MAX_MESSAGE_LEN = 200;

function truncate(text) {
    if (!text) return '';
    const value = String(text).trim();
    if (!value) return '';
    return value.length > MAX_MESSAGE_LEN ? `${value.slice(0, MAX_MESSAGE_LEN)}...` : value;
}

async function readBlob(blob) {
    try {
        if (typeof blob.text === 'function') {
            return await blob.text();
        }
        return await new Promise((resolve) => {
            const reader = new FileReader();
            reader.onload = () => resolve(String(reader.result || ''));
            reader.onerror = () => resolve('');
            reader.readAsText(blob);
        });
    } catch (error) {
        console.warn('读取响应内容失败:', error);
        return '';
    }
}

/**
 * 从后端响应体里提取可展示的 message。
 * 支持：JSON 字符串、{ message } 对象、Blob（导出接口的错误响应）、纯文本。
 */
export async function extractApiMessage(payload, fallback = '') {
    if (payload === null || payload === undefined) return fallback;
    if (typeof payload === 'string') {
        const text = payload.trim();
        if (!text) return fallback;
        if (text.startsWith('{') || text.startsWith('[')) {
            try {
                return await extractApiMessage(JSON.parse(text), fallback);
            } catch (error) {
                return truncate(text) || fallback;
            }
        }
        return truncate(text) || fallback;
    }
    if (typeof Blob !== 'undefined' && payload instanceof Blob) {
        return await extractApiMessage(await readBlob(payload), fallback);
    }
    if (typeof payload === 'object') {
        const candidate = payload.message ?? payload.msg ?? payload.error ?? payload.errmsg;
        if (typeof candidate === 'string' && candidate.trim()) {
            return truncate(candidate);
        }
        if (candidate && typeof candidate === 'object') {
            return await extractApiMessage(candidate, fallback);
        }
        // 不把整个对象直接弹出来
        return fallback;
    }
    return truncate(payload) || fallback;
}

/**
 * 把 axios 错误转换成可展示的文案：优先后端 message，其次中文化的网络/超时提示。
 */
export async function resolveErrorMessage(error, fallback = '操作失败') {
    if (!error) return fallback;
    if (error.__apiMessage) return error.__apiMessage;

    const fromData = await extractApiMessage(error.response?.data, '');
    if (fromData) return fromData;

    const raw = typeof error.message === 'string' ? error.message.trim() : '';
    const status = error.response?.status;

    if (error.code === 'ECONNABORTED' || /timeout/i.test(raw)) {
        return '请求超时，请检查网络后重试';
    }
    if (/Network Error/i.test(raw)) {
        return '网络连接失败，请检查网络或服务器地址';
    }
    if (raw && !/^Request failed with status code/i.test(raw)) {
        return truncate(raw) || fallback;
    }
    if (status === 401) return '会话已过期，请重新登录';
    if (status) return `请求失败（状态码：${status}）`;
    return fallback;
}

/**
 * 统一的错误弹窗：自动提取后端 message，并对同一个错误只提示一次。
 */
export async function notifyApiError(error, fallback = '操作失败') {
    if (error && typeof error === 'object' && error.__apiNotified) {
        return error.__apiMessage || fallback;
    }
    const message = await resolveErrorMessage(error, fallback);
    if (error && typeof error === 'object') {
        error.__apiNotified = true;
        error.__apiMessage = message;
    }
    showError(message);
    return message;
}

/**
 * HTTP 200 但业务失败（success=false）时的统一提示。
 */
export async function notifyApiResponseError(response, fallback = '操作失败') {
    const message = await extractApiMessage(response?.data, fallback);
    showError(message);
    return message;
}

/**
 * 判断接口是否成功：code=200 且 success 不为 false。
 */
export function isApiSuccess(response) {
    const body = response?.data;
    if (!body || typeof body !== 'object') return false;
    const codeOk = body.code === 200 || body.code === 0 || body.code === '200';
    return codeOk && body.success !== false;
}
