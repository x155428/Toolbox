<template>
  <div class="auth-shell">
    <main class="auth-card">
      <header class="auth-header">
        <div class="auth-brand">
          <span class="auth-brand__mark"><AuthIcon name="shield" /></span>
          <span class="auth-brand__name">密码管理器</span>
        </div>
        <h1 class="auth-title">欢迎回来</h1>
        <p class="auth-subtitle">验证身份后即可安全管理你的密码</p>
      </header>

      <details class="auth-server">
        <summary class="auth-server__summary">
          <AuthIcon name="server" />
          服务器设置
          <code>{{ savedServerAddress }}:{{ savedServerPort }}</code>
          <AuthIcon name="chevron" />
        </summary>
        <div class="auth-server__body">
          <label class="auth-field">
            <span>服务器地址</span>
            <div class="auth-input-wrap">
              <input v-model="savedServerAddress" class="auth-input auth-input--plain" type="text"
                placeholder="例如：localhost 或 example.com" autocomplete="url" />
            </div>
          </label>
          <label class="auth-field">
            <span>服务器端口</span>
            <div class="auth-input-wrap">
              <input v-model="savedServerPort" class="auth-input auth-input--plain" type="text"
                placeholder="默认 8443" inputmode="numeric" />
            </div>
          </label>
          <button type="button" class="auth-button auth-button--soft" @click="saveServerConfig">保存配置</button>
        </div>
      </details>

      <div class="auth-section-label">账号登录</div>
      <form @submit.prevent>
        <label class="auth-field">
          <span>账号</span>
          <div class="auth-input-wrap">
            <AuthIcon name="user" />
            <input v-model="username" class="auth-input" type="text" placeholder="请输入账号名"
              autocomplete="username" @keydown.enter="loginWithPassword" />
          </div>
        </label>
        <label class="auth-field">
          <span>密码</span>
          <div class="auth-input-wrap">
            <AuthIcon name="lock" />
            <input v-model="password" class="auth-input" type="password" placeholder="请输入密码"
              autocomplete="current-password" @keydown.enter="loginWithPassword" />
          </div>
        </label>
        <button type="button" class="auth-button auth-button--primary" @click="loginWithPassword">
          登录 <AuthIcon name="arrow" />
        </button>
      </form>

      <footer class="auth-links">
        <router-link class="auth-link" to="/register">没有账号？<strong>立即注册</strong></router-link>
        <router-link class="auth-link" to="/recover">忘记密码？<strong>找回密码</strong></router-link>
      </footer>
    </main>

    <el-dialog class="auth-dialog" v-model="totpDialogVisible" title="双重验证" width="420px"
      :before-close="handleTotpDialogClose">
      <el-form label-width="88px">
        <el-form-item label="用户名">
          <el-input v-model="totpUsername" disabled></el-input>
        </el-form-item>
        <el-form-item label="验证码">
          <el-input v-model="totpCode" placeholder="请输入 6 位或 8 位数字验证码" maxlength="8" show-word-limit
            @keyup.enter="verifyTotpCode" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="handleTotpDialogClose">取消</el-button>
        <el-button type="primary" @click="verifyTotpCode">验证并登录</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup>
  import { showError, showInfo, showSuccess } from '@/js/feedback.js';
import { ref, onMounted } from 'vue';
import AuthIcon from './AuthIcon.vue';
  import { useRouter } from 'vue-router';
  import keyExchange from '@/js/keyExchange.js'
  import { checkSession } from '@/js/checkSession.js';
  import { useAuthStore } from '@/store/auth';
  import http from '@/js/http.js'
  import { notifyApiError, notifyApiResponseError } from '@/js/apiFeedback.js';
  //import { isAxiosError } from 'axios';

  // 响应式数据
  const username = ref('');
  const password = ref('');
  const router = useRouter();
  const savedServerAddress = ref('');
  const savedServerPort = ref('');
  // TOTP验证相关
  const totpDialogVisible = ref(false);
  const totpUsername = ref('');
  const totpCode = ref('');

  // 账号密码登录
  const loginWithPassword = async () => {
    // 判空处理
    if (!username.value || !password.value) {
      showError('账号和密码不能为空')
      return;
    }
    try {
      // 交换临时通信密钥
      const tmpAesKey = await keyExchange.getAesKey();

      // 构建登录数据
      const loginData = {
        username: username.value,
        password: password.value,
      };
      const loginJsonDataStr = JSON.stringify(loginData);

      // 加密登录信息
      const encryptedResult = await keyExchange.encryptData(loginJsonDataStr, tmpAesKey);

      // 组合加密数据和iv
      const loginPayload = {
        iv: encryptedResult.iv,   // 初始化向量 (IV)
        encryptedData: encryptedResult.encryptedData // 加密数据
      };

      const authStore = useAuthStore();

      // 发送登录信息到服务器
      const response = await http.post(`/login`, loginPayload, {
        withCredentials: true,
        headers: {
          'Content-Type': 'application/json'
        }
      });

      // 处理成功响应
      const data = response.data;

      if (data.message === 'Success') {
        showSuccess('登录成功！')
        authStore.login(username.value, ["user.isLogin"]);
        router.push('/settings'); // 跳转到配置中心
      } else if (data.message === 'TOTP') {
        // 打开TOTP验证对话框
        totpUsername.value = username.value;
        totpCode.value = '';
        totpDialogVisible.value = true;
      } else {
        authStore.logout();
        await notifyApiResponseError(response, '未知错误');
      }
    } catch (error) {
      await notifyApiError(error, '登录失败，请稍后重试');
    }
  };

  // 页面加载时检查会话
  onMounted(async () => {
    const localSavedServerAddress = localStorage.getItem('savedServerAddress');
    const localSavedServerPort = localStorage.getItem('savedServerPort');
    if (localSavedServerAddress && localSavedServerPort) {
      savedServerAddress.value = localSavedServerAddress;
      savedServerPort.value = localSavedServerPort;
    } else {
      savedServerAddress.value = window.location.hostname;
      savedServerPort.value = 8443;
    }
    const isLogin = await checkSession();
    if (isLogin) {
      router.push('/settings');
    } else {
      showInfo('会话过期，请重新登录')
    };
  });

  const saveServerConfig = () => {
    // 保存服务器地址和端口到 localStorage
    localStorage.setItem('savedServerAddress', savedServerAddress.value);
    localStorage.setItem('savedServerPort', savedServerPort.value);
    showSuccess('服务器配置已保存')
  };

  // 处理TOTP对话框关闭
  const handleTotpDialogClose = () => {
    totpDialogVisible.value = false;
    // 重置TOTP相关数据
    totpUsername.value = '';
    totpCode.value = '';
  };

  // 验证TOTP码
  const verifyTotpCode = async () => {
    // 判空处理
    if (!totpCode.value || (totpCode.value.length !== 6 && totpCode.value.length !== 8) || !/^\d+$/.test(totpCode.value)) {
      showError('请输入6位或8位数字TOTP验证码')
      return;
    }

    // 交换临时通信密钥
    const tmpAesKey = await keyExchange.getAesKey();

    // 构建TOTP验证数据
    const totpData = {
      username: totpUsername.value,
      code: totpCode.value
    };
    const totpJsonDataStr = JSON.stringify(totpData);

    // 加密TOTP验证信息
    const encryptedResult = await keyExchange.encryptData(totpJsonDataStr, tmpAesKey);

    // 组合加密数据和iv
    const totpPayload = {
      iv: encryptedResult.iv,
      encryptedData: encryptedResult.encryptedData
    };

    const authStore = useAuthStore();

    try {
      // 发送TOTP验证信息到服务器
      const response = await http.post(`/verifyTotp`, totpPayload, {
        withCredentials: true,
        headers: {
          'Content-Type': 'application/json'
        }
      });

      // 处理响应
      const data = response.data;
      if (data.message === 'Success') {
        showSuccess("TOTP验证成功！")
        totpDialogVisible.value = false;
        authStore.login(totpUsername.value, ["user.isLogin"]);
        router.push('/settings'); // 跳转到配置中心
      } else {
        showError(data.message || 'TOTP验证失败')
      }
    } catch (error) {
      await notifyApiError(error, 'TOTP验证失败，请稍后重试');
    }
  };

</script>

<style scoped>
  .container {
    background: linear-gradient(135deg, #f8f9fa 0%, #e9ecef 100%);
    border-radius: 12px;
    box-shadow: 0 4px 20px rgba(0, 0, 0, 0.15);
    border: 1px solid var(--border-color-light);
    padding: 32px;
    width: 400px;
    max-width: 90vw;
    position: relative;
    transition: all 0.3s ease;
  }

  .container:hover {
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.2);
  }

  h2 {
    text-align: center;
    margin-bottom: 24px;
    color: var(--text-main);
    font-family: 'Inter', sans-serif;
    font-size: 24px;
    font-weight: 600;
  }

  .toggle-buttons {
    display: flex;
    justify-content: center;
    margin-bottom: 20px;
    gap: 8px;
  }

  .toggle-buttons button {
    padding: 10px 20px;
    border: 1px solid var(--border-color-light);
    border-radius: 6px;
    cursor: pointer;
    background-color: var(--bg-muted);
    color: var(--text-secondary);
    transition: all 0.3s ease;
    font-weight: 500;
  }

  .toggle-buttons button.active {
    background-color: var(--color-primary);
    color: white;
    border-color: var(--color-primary);
  }

  input[type="text"],
  input[type="file"],
  input[type="password"] {
    width: 100%;
    padding: 12px 16px;
    margin: 12px 0;
    border: 1px solid var(--border-color-light);
    border-radius: 6px;
    box-sizing: border-box;
    font-size: 16px;
    background-color: var(--bg-container);
    color: var(--text-main);
    transition: all 0.3s ease;
  }

  input:focus {
    border-color: var(--color-primary);
    box-shadow: 0 0 0 2px rgba(22, 93, 255, 0.1);
    outline: none;
  }

  .input-group {
    margin-bottom: 20px;
  }

  button.submit {
    width: 100%;
    padding: 12px;
    background-color: var(--color-primary);
    color: white;
    border: none;
    border-radius: 6px;
    font-size: 16px;
    font-weight: 500;
    cursor: pointer;
    transition: all 0.3s ease;
    margin-top: 8px;
  }

  button.submit:hover {
    background-color: var(--color-primary-hover);
    box-shadow: 0 4px 12px rgba(22, 93, 255, 0.3);
  }

  .button-container {
    display: flex;
    justify-content: space-between;
    margin-top: 20px;
  }

  .switch {
    background: none;
    border: none;
    color: var(--color-primary);
    cursor: pointer;
    font-size: 14px;
    text-decoration: none;
    transition: color 0.3s ease;
  }

  .switch:hover {
    color: var(--color-primary-hover);
    transform: none;
    box-shadow: none;
  }

  /* 响应式设计 */
  @media (max-width: 768px) {
    .container {
      width: 90vw;
      padding: 24px;
    }

    .button-container {
      flex-direction: column;
      gap: 10px;
    }

    .switch {
      width: 100%;
      text-align: center;
    }
  }

  button.submit {
    padding: 10px;
    background-color: var(--color-primary);
    color: white;
    border: none;
    border-radius: 4px;
    cursor: pointer;
    width: 100%;
    margin-top: 10px;
  }

  button.submit:hover {
    background-color: var(--color-primary-hover);
  }

  .input-group input {
    display: block;
    width: 100%;
    padding: 8px;
    margin: 10px 0;
  }

  .button-container {
    margin-top: 20px;
    display: flex;
    justify-content: center;
    gap: 20px;
    flex-wrap: wrap;
  }

  button.switch {
    background: none;
    color: var(--color-primary);
    border: none;
    padding: 8px 15px;
    cursor: pointer;
    text-decoration: underline;
    margin-top: 5px;
    font-size: 14px;
  }

  .switch:hover {
    color: var(--color-primary-hover);
    transform: none;
    box-shadow: none;
  }

  /* 确保el-segmented组件与输入框样式协调 */
  :deep(.el-segmented) {
    margin: 0 auto;
  }

  /* 优化表单元素间距 */
  .input-group {
    margin-top: 20px;
  }
</style>