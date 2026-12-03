/**
 * 统一消息提示封装。
 *
 * 所有业务代码统一使用这里的方法，不要直接调用 ElMessage / ElNotification，
 * 以便集中控制提示的图标、配色、停留时长、出现位置、是否可关闭等属性。
 * 提示统一出现在右下角，从下向上堆叠，不遮挡顶部导航和操作区。
 */
import { ElNotification } from 'element-plus';

// 普通提示的公共配置
const BASE_OPTIONS = {
    position: 'bottom-right',
    offset: 20,       // 距页面右下角 20px
    showClose: false,
    duration: 1500,   // 1.5 秒自动关闭
};

// 错误提示需要更长的阅读时间
const ERROR_OPTIONS = {
    ...BASE_OPTIONS,
    duration: 2500,
};

/**
 * 通用提示，业务代码一般不直接调用，使用下方语义化方法。
 * @param {string} message 提示内容
 * @param {'success'|'warning'|'info'|'error'} type 提示类型
 * @param {object} options 单次覆盖配置（如 duration、offset）
 */
export function showMessage(message, type = 'info', options = {}) {
    return ElNotification({
        ...BASE_OPTIONS,
        message: message ?? '',
        type,
        ...(type === 'error' ? ERROR_OPTIONS : {}),
        ...options,
    });
}

export function showSuccess(message, options) {
    return showMessage(message, 'success', options);
}

export function showError(message, options) {
    return showMessage(message, 'error', options);
}

export function showWarning(message, options) {
    return showMessage(message, 'warning', options);
}

export function showInfo(message, options) {
    return showMessage(message, 'info', options);
}
