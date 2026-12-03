<template>
  <div class="auth-shell">
    <main class="auth-card auth-card--wide">
      <header class="auth-header">
        <div class="auth-brand">
          <span class="auth-brand__mark"><AuthIcon name="shield" /></span>
          <span class="auth-brand__name">密码管理器</span>
        </div>
        <h1 class="auth-title">找回密码</h1>
        <p class="auth-subtitle">使用注册时的账号与自定义信息恢复访问</p>
      </header>

      <div class="auth-notice">
        <AuthIcon name="alert" />
        <span>信息需与注册时完全一致，顺序不限。出于安全考虑，该操作仅允许从服务端本机（127.0.0.1 / localhost）发起。</span>
      </div>

      <form @submit.prevent>
        <label class="auth-field">
          <span>账号名</span>
          <div class="auth-input-wrap">
            <AuthIcon name="user" />
            <input v-model="username" class="auth-input" type="text" placeholder="请输入注册时的账号名"
              autocomplete="username" required />
          </div>
        </label>

        <div class="auth-section-label">
          自定义信息
          <span>请填写全部已设置项</span>
        </div>
        <div v-for="(_, index) in customInfoFields" :key="index" class="auth-custom-row">
          <div class="auth-input-wrap">
            <span class="auth-custom-row__index">{{ String(index + 1).padStart(2, '0') }}</span>
            <input v-model="customInfoFields[index]" class="auth-input" type="text"
              :placeholder="'自定义信息 ' + (index + 1)" />
          </div>
          <button v-if="index > 0" type="button" class="auth-icon-button" aria-label="删除该项"
            @click="removeCustomInfo(index)">
            <AuthIcon name="close" />
          </button>
        </div>

        <button type="button" class="auth-button auth-button--ghost auth-add" @click="addCustomInfoField">
          <AuthIcon name="plus" /> 增加自定义信息
        </button>
        <button type="button" class="auth-button auth-button--primary" :disabled="loading" @click="recover">
          <AuthIcon name="key" /> {{ loading ? '正在找回…' : '找回密码' }}
        </button>
      </form>

      <div v-if="recoveredPassword" class="auth-result">
        <div class="auth-result__label"><AuthIcon name="check" /> 已找回账号密码</div>
        <div class="auth-result__value">{{ recoveredPassword }}</div>
        <button type="button" class="auth-button auth-button--soft" @click="copyPassword">
          <AuthIcon name="copy" /> 复制密码
        </button>
        <div class="auth-result__hint">登录成功后建议立即修改密码。</div>
      </div>

      <footer class="auth-links auth-links--center">
        <router-link class="auth-link" to="/">想起来了？<strong>返回登录</strong></router-link>
      </footer>
    </main>
  </div>
</template>

<script setup>
import { ref } from 'vue';
import AuthIcon from './AuthIcon.vue';
import { showError, showSuccess } from '@/js/feedback.js';
import http from '@/js/http.js';
import keyExchange from '@/js/keyExchange.js';
import { isApiSuccess, notifyApiError, notifyApiResponseError } from '@/js/apiFeedback.js';

const username = ref('');
const customInfoFields = ref(['']);
const loading = ref(false);
const recoveredPassword = ref('');

function addCustomInfoField() {
  customInfoFields.value.push('');
}

function removeCustomInfo(index) {
  customInfoFields.value.splice(index, 1);
}

async function recover() {
  // 与注册页保持一致：只过滤空串，不裁剪空白，保证哈希输入完全相同
  const name = username.value;
  const info = customInfoFields.value.filter((item) => item !== '');
  if (!name) {
    showError('请输入账号名');
    return;
  }
  if (info.length === 0) {
    showError('请至少填写一项自定义信息');
    return;
  }

  loading.value = true;
  recoveredPassword.value = '';
  try {
    const tmpAesKey = await keyExchange.getAesKey();
    const encrypted = await keyExchange.encryptData(
      JSON.stringify({ username: name, customInfo: info }),
      tmpAesKey,
    );
    const response = await http.post('/recoverPassword', {
      iv: encrypted.iv,
      encryptedData: encrypted.encryptedData,
    }, {
      withCredentials: true,
      headers: { 'Content-Type': 'application/json' },
    });

    if (!isApiSuccess(response)) {
      await notifyApiResponseError(response, '找回失败，请稍后重试');
      return;
    }

    const result = response.data?.data;
    if (!result?.iv || !result?.encryptedPassword) {
      showError('服务端未返回密码数据，请联系管理员');
      return;
    }
    const iv = Uint8Array.from(atob(result.iv), (c) => c.charCodeAt(0));
    const encryptedPassword = Uint8Array.from(atob(result.encryptedPassword), (c) => c.charCodeAt(0));
    recoveredPassword.value = await keyExchange.decryptAES(encryptedPassword, tmpAesKey, iv);
    showSuccess('已找回密码');
  } catch (error) {
    await notifyApiError(error, '找回失败，请稍后重试');
  } finally {
    loading.value = false;
  }
}

async function copyPassword() {
  if (!recoveredPassword.value) return;
  try {
    await navigator.clipboard.writeText(recoveredPassword.value);
    showSuccess('密码已复制');
  } catch (error) {
    showError('复制失败，请手动选择密码文本');
  }
}
</script>

<style scoped>
.container {
  background: linear-gradient(135deg, #f8f9fa 0%, #e9ecef 100%);
  border-radius: 12px;
  box-shadow: 0 4px 20px rgba(0, 0, 0, 0.15);
  border: 1px solid var(--border-color-light);
  padding: 32px;
  width: 460px;
  max-width: 90vw;
  transition: all 0.3s ease;
}

h2 {
  text-align: center;
  margin-bottom: 12px;
  color: var(--text-main);
  font-family: 'Inter', sans-serif;
  font-size: 24px;
  font-weight: 600;
}

.tip {
  margin: 0 0 16px;
  color: var(--text-secondary);
  font-size: 13px;
  line-height: 1.6;
}

input[type="text"] {
  width: 100%;
  padding: 12px 16px;
  margin: 8px 0;
  border: 1px solid var(--border-color-light);
  border-radius: 6px;
  box-sizing: border-box;
  font-size: 16px;
  background-color: var(--bg-container);
  color: var(--text-main);
}

input:focus {
  border-color: var(--color-primary);
  outline: none;
}

.custom-info-container {
  display: flex;
  align-items: center;
  gap: 8px;
}

.btn-delete-custom-info,
.btn-add-custom-info,
.btn-copy {
  padding: 8px 12px;
  border: 1px solid var(--border-color-light);
  border-radius: 6px;
  background: var(--bg-muted);
  color: var(--text-secondary);
  cursor: pointer;
  white-space: nowrap;
}

.btn-add-custom-info {
  margin: 8px 0;
}

.btn-submit {
  width: 100%;
  padding: 12px;
  background-color: var(--color-primary);
  color: white;
  border: none;
  border-radius: 6px;
  font-size: 16px;
  font-weight: 500;
  cursor: pointer;
  margin-top: 8px;
}

.btn-submit:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

.result {
  margin-top: 20px;
  padding: 16px;
  border: 1px solid var(--color-primary);
  border-radius: 8px;
  background: var(--bg-container);
}

.result-label {
  font-size: 12px;
  color: var(--text-secondary);
}

.result-value {
  font-size: 18px;
  font-weight: 600;
  color: var(--text-main);
  word-break: break-all;
  margin: 6px 0 10px;
}

.result-hint {
  margin-top: 10px;
  font-size: 12px;
  color: var(--text-secondary);
}

.btn-switch {
  display: block;
  margin: 20px auto 0;
  background: none;
  border: none;
  color: var(--color-primary);
  cursor: pointer;
  font-size: 14px;
}
</style>
