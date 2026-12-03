<template>
  <div class="settings-page">
    <!-- 设置区域 -->
    <div class="settings-sections">
      <!-- 基础配置：系统名称 / 会话超时 / 天气 API -->
      <section class="setting-section">
        <h2>基础配置</h2>
        <el-form label-width="92px" class="compact-form">
          <el-form-item label="系统名称">
            <el-input v-model="systemNameTmp" placeholder="请输入系统名称" />
            <el-button type="primary" @click="saveSystemName">保存</el-button>
          </el-form-item>
          <el-form-item label="会话超时">
            <el-input-number v-model="timeoutTmp" :min="1" :max="21600" controls-position="right" />
            <span class="unit">秒</span>
            <el-button type="primary" @click="saveSecuritySettings">保存</el-button>
          </el-form-item>
          <el-form-item label="天气 API">
            <el-input v-model="weatherApiKey" placeholder="请输入天气 API Key" />
            <el-button type="primary" @click="saveWeatherApiKey">保存</el-button>
            <el-button type="danger" plain @click="clearWeatherApiKey">清除</el-button>
          </el-form-item>
        </el-form>
      </section>

      <!-- 密钥设置 -->
      <section class="setting-section">
        <h2>
          密钥文件配置
          <el-tooltip placement="top"
            content="上传注册时生成的密钥文件（自动解析），或手动填写 Hex / Base64 密钥。同步到服务端可使用全部功能；仅配置到前端时只有前端加解密可用。">
            <el-icon class="tip-icon">
              <QuestionFilled />
            </el-icon>
          </el-tooltip>
        </h2>
        <el-tabs v-model="activeKeyTab" type="card" class="key-tabs">
          <!-- 文件上传标签 -->
          <el-tab-pane label="文件上传" name="upload">
            <el-upload class="key-upload" drag action="''" :before-upload="handleBeforeUpload" :limit="1"
              :on-exceed="handleExceed">
              <el-icon class="upload-icon">
                <UploadFilled />
              </el-icon>
              <div class="upload-text">点击或拖拽密钥文件到此处</div>
            </el-upload>
          </el-tab-pane>

          <!-- 手动输入标签 -->
          <el-tab-pane label="手动输入" name="manual">
            <el-form label-width="92px" class="compact-form">
              <el-form-item label="密钥 Hex">
                <el-input v-model="aesKey" placeholder="请输入十六进制密钥" />
              </el-form-item>
              <el-form-item label="密钥 Base64">
                <el-input v-model="aesKeyBase64" placeholder="请输入 Base64 密钥" />
              </el-form-item>
            </el-form>
          </el-tab-pane>
        </el-tabs>

        <!-- 保存按钮 -->
        <div class="saveBtn">
          <el-button type="primary" @click="saveKeyToWeb">仅配置到前端</el-button>
          <el-button type="primary" plain @click="saveKeyToCS">同时配置到服务端</el-button>
          <el-button type="danger" plain @click="clearKey">清除密钥</el-button>
        </div>
      </section>


    </div>
  </div>
</template>

<script setup>
  import { showError, showSuccess } from '@/js/feedback.js';
import { reactive, inject, onMounted, ref, watch } from "vue";
  import { UploadFilled, QuestionFilled } from '@element-plus/icons-vue'
  import { getServerAddress } from '@/js/getServerAddress.js';
  import http from '@/js/http.js';
  import { isAxiosError } from 'axios';
  import { notifyApiError, notifyApiResponseError, isApiSuccess } from '@/js/apiFeedback.js';

  const systemName = inject('systemName');// 系统名称配置
  const timeout = inject('timeout');// 会话超时时间（分钟）
  const weatherApiKey = inject('weatherApiKey');// 天气 API Key

  const activeKeyTab = ref('upload');// 密钥配置当前标签（upload / manual）
  const aesKey = ref('');// 手动输入的密钥
  const fileList = reactive([]);// 上传文件列表
  const aesKeyBase64 = ref('');// 手动输入的密钥Base64
  const systemNameTmp = ref('');// 系统名称配置临时变量
  const timeoutTmp = ref('');// 会话超时时间（分钟）临时变量
  const weatherApiKeyTmp = ref('');// 天气 API Key临时变量

  // 保存天气 API Key（仅保存到本地，不发送到服务器）
  const saveWeatherApiKey = () => {
    // 保存到本地存储
    localStorage.setItem('weatherApiKey', weatherApiKey.value);
    showSuccess('天气 API Key 已保存到本地')

    // 触发自定义事件，通知天气组件刷新数据
    const event = new CustomEvent('weatherApiKeyChanged', { detail: { newKey: weatherApiKey.value } });
    window.dispatchEvent(event);
  };

  // 清除天气 API Key
  const clearWeatherApiKey = () => {
    // 清除本地存储中的天气 API Key
    localStorage.removeItem('weatherApiKey');
    // 清空输入框
    weatherApiKey.value = '';
    showSuccess('天气 API Key 已清除')

    // 触发自定义事件，通知天气组件刷新数据
    const event = new CustomEvent('weatherApiKeyChanged', { detail: { newKey: null } });
    window.dispatchEvent(event);
  };


  watch(systemName, val => {
    if (val !== undefined && val !== null) {
      systemNameTmp.value = val
    }
  }, { immediate: true })

  watch(timeout, val => {
    if (val !== undefined && val !== null) {
      timeoutTmp.value = val
    }
  }, { immediate: true })

  watch(weatherApiKey, val => {
    if (val !== undefined && val !== null) {
      weatherApiKeyTmp.value = val
    }
  }, { immediate: true })
  onMounted(() => {
    systemNameTmp.value = systemName.value;
    timeoutTmp.value = timeout.value;
    weatherApiKeyTmp.value = weatherApiKey.value;
    // 获取密钥
    const aesKeyFromLocalStorage = localStorage.getItem('aesKey');
    if (aesKeyFromLocalStorage) {
      aesKey.value = aesKeyFromLocalStorage;
    }
    // 获取密钥base64
    const aesKeyBase64FromLocalStorage = localStorage.getItem('aesKeyBase64');
    if (aesKeyBase64FromLocalStorage) {
      aesKeyBase64.value = aesKeyBase64FromLocalStorage;
    }
  });

  const handleExceed = (files, fileList) => {
    // 如果文件超出了限制数量，移除旧的文件并添加新文件
    fileList.splice(0, fileList.length, files[files.length - 1]); // 保留最新的文件，删除旧文件
  };

  // 保存系统名称到服务器的逻辑
  const saveSystemName = async () => {
    const data = {
      data: { sysName: systemNameTmp.value }, // 设置的系统名称
      setType: 'systemName',   // 设置类型
    };
    try {
      // 使用 Axios 发送 POST 请求
      const response = await http.post("/setting", data, {
        headers: {
          'Content-Type': 'application/json'
        }
      });

      if (isApiSuccess(response)) {
        systemName.value = response.data.data;
        showSuccess('系统名称保存成功')
      } else {
        await notifyApiResponseError(response, '系统名称保存失败');
      }
    } catch (error) {
      await notifyApiError(error, '系统名称保存失败，请稍后重试');
    }
  };

  const handleBeforeUpload = async (file) => {
    try {
      const reader = new FileReader();

      // 读取文件内容为文本
      reader.onload = (event) => {
        const fileContent = event.target.result;
        console.log("文件内容读取成功:", fileContent);

        // 使用正则表达式提取 AES 密钥
        const aesKeyMatch = fileContent.match(/-----BEGIN AES KEY-----([\s\S]*?)-----END AES KEY-----/);
        if (aesKeyMatch) {
          aesKeyBase64.value = aesKeyMatch[1].trim(); // 提取并去掉多余的空白字符
          const aesKeyDecoded = atob(aesKeyBase64.value);
          const decodedBuffer = new Uint8Array(aesKeyDecoded.length);
          for (let i = 0; i < aesKeyDecoded.length; i++) {
            decodedBuffer[i] = aesKeyDecoded.charCodeAt(i);
          }
          const aesKeyHex = Array.from(decodedBuffer).map(byte => byte.toString(16).padStart(2, '0')).join('');
          //console.log("aes密钥：", aesKeyHex);

          aesKey.value = aesKeyHex; // 更新到密钥输入框
          showSuccess("密钥文件上传成功，AES 密钥已提取！")
        } else {
          showError("未找到有效的 AES 密钥，请检查文件格式。")
        }
      };

      // 错误处理
      reader.onerror = (event) => {
        console.error("文件读取失败:", event.target.error);
        alert("文件读取失败，请检查文件格式或文件内容！");
      };

      // 开始读取文件内容
      reader.readAsText(file);

      // 返回 false 防止自动上传
      return false;
    } catch (error) {
      console.error("处理文件时发生错误:", error);
      alert("处理文件失败，请稍后重试！");
      return false;
    }
  };

  // 安全设置
  const saveSecuritySettings = async () => {
    try {
      // 发送请求
      const response = await http.post("/setting", {
        data: { timeout: timeoutTmp.value, },
        setType: 'security',
      }, {
        headers: {
          'Content-Type': 'application/json'
        }
      });
      if (isApiSuccess(response)) {
        timeout.value = response.data.data;
        showSuccess('安全设置已成功保存！')
      } else {
        await notifyApiResponseError(response, '安全设置保存失败，请稍后重试');
      }
    } catch (error) {
      await notifyApiError(error, '安全设置保存失败，请稍后重试');
    }
  };

  // 保存密钥到web本地存储
  const saveKeyToWeb = async () => {
    try {
      if (aesKey.value && aesKeyBase64.value) {
        localStorage.setItem('aesKey', aesKey.value);
        localStorage.setItem('aesKeyBase64', aesKeyBase64.value);
        showSuccess('密钥已成功保存到前端！')
      } else if (aesKeyBase64.value) {
        // 根据 aesKeyBase64 计算 aesKey
        const aesKeyDecoded = atob(aesKeyBase64.value);
        const decodedBuffer = new Uint8Array(aesKeyDecoded.length);
        for (let i = 0; i < aesKeyDecoded.length; i++) {
          decodedBuffer[i] = aesKeyDecoded.charCodeAt(i);
        }
        const aesKeyHex = Array.from(decodedBuffer).map(byte => byte.toString(16).padStart(2, '0')).join('');
        aesKey.value = aesKeyHex;
        localStorage.setItem('aesKey', aesKey.value);
        localStorage.setItem('aesKeyBase64', aesKeyBase64.value);
        showSuccess('密钥已成功保存到前端！')
      } else if (aesKey.value) {
        // 根据 aesKey 计算 aesKeyBase64
        const aesKeyBytes = aesKey.value.match(/.{1,2}/g).map(byte => parseInt(byte, 16));
        const aesKeyDecoded = String.fromCharCode(...aesKeyBytes);
        aesKeyBase64.value = btoa(aesKeyDecoded);
        localStorage.setItem('aesKey', aesKey.value);
        localStorage.setItem('aesKeyBase64', aesKeyBase64.value);
        showSuccess('密钥已成功保存到前端！')
      } else {
        showError('请先上传密钥文件或手动输入密钥！')
        return;
      }
    } catch (error) {
      await notifyApiError(error, '保存密钥到前端时出错');
    }
  };

  // 保存密钥到web本地存储和服务端
  const saveKeyToCS = async () => {
    // 本地保存密钥
    saveKeyToWeb();

    // 准备请求数据
    const payload = {
      aesKey: aesKey.value,
      aesKeyBase64: aesKeyBase64.value
    };

    try {
      // 发送加密请求
      const response = await http.post("/saveKeyToCS", payload, {
        headers: {
          'Content-Type': 'application/json',
        }
      });

      if (isApiSuccess(response)) {
        showSuccess('密钥已成功同步到服务端！')
      } else {
        await notifyApiResponseError(response, '同步到服务端失败');
      }
    } catch (error) {
      await notifyApiError(error, '同步密钥到服务端失败，请稍后重试');
    }
  };

  // 清除密钥
  const clearKey = async () => {
    // 清除本地保存的密钥信息
    localStorage.removeItem('aesKey');
    localStorage.removeItem('aesKeyBase64');
    showSuccess("本地密钥已清除！")
    aesKey.value = '';
    aesKeyBase64.value = '';

    try {
      // 发送请求到服务器清除密钥
      const response = await http.get("/clearKey", {
        headers: {
          'Content-Type': 'application/json',
        }
      });

      if (isApiSuccess(response)) {
        showSuccess(response.data.data)
      } else {
        await notifyApiResponseError(response, '清除服务端密钥失败');
      }
    } catch (error) {
      await notifyApiError(error, '清除服务端密钥失败，请稍后重试');
    }
  };
</script>

<style scoped>
  /* 页面整体样式（作为配置中心内嵌面板使用，外壳与滚动交给外层容器） */
  .settings-page {
    width: 100%;
    font-family: inherit;
    transition: all 0.3s ease;
  }

  /* 标题样式 */
  .header {
    text-align: center;
    margin-bottom: 30px;
    padding-bottom: 20px;
    border-bottom: 1px solid var(--border-light);
  }

  .header h1 {
    font-size: 28px;
    color: var(--text-main);
    margin-bottom: 10px;
    font-weight: 600;
  }

  .header p {
    font-size: 16px;
    color: var(--text-secondary);
  }

  /* 设置区域样式：单列，每个配置块占一行 */
  .settings-sections {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 25px;
    padding-right: 0;
  }

  /* 每个设置区域 - 分块卡片样式 */
  .setting-section {
    padding: 25px;
    background: var(--bg-container);
    border-radius: 12px;
    box-shadow: var(--shadow-sm);
    border: 1px solid var(--border-color-light);
    transition: all 0.3s ease;
  }

  .setting-section:hover {
    transform: translateY(-2px);
    box-shadow: var(--shadow-md);
  }

  .setting-section h2 {
    font-size: 20px;
    color: var(--text-main);
    margin-bottom: 20px;
    border-left: 4px solid var(--color-primary);
    padding-left: 15px;
    font-weight: 600;
  }

  /* 表单项单位样式 */
  .unit {
    margin-left: 10px;
    font-size: 14px;
    color: var(--text-secondary);
  }

  /* 按钮样式 */
  .saveBtn {
    text-align: center;
    margin-top: 25px;
  }

  .el-button {
    margin-right: 10px;
    transition: all 0.3s ease;
  }

  .el-button:hover {
    transform: translateY(-1px);
  }

  /* 文件上传区域样式 */
  .file-upload-area {
    width: 100%;
    align-items: center;
    padding: 5px;
    border: 2px dashed var(--color-primary);
    border-radius: 10px;
    background-color: var(--bg-container);
    cursor: pointer;
    text-align: center;
    margin-top: 20px;
    transition: all 0.3s ease;
  }

  .file-upload-area:hover {
    border-color: var(--color-primary-hover);
    background-color: var(--bg-muted);
  }

  /* Element Plus 组件样式覆盖 */
  .el-input__wrapper {
    border-color: var(--border-color-light);
    transition: border-color 0.3s ease;
  }

  .el-input__wrapper:focus-within {
    border-color: var(--color-primary) !important;
    box-shadow: 0 0 0 2px rgba(64, 158, 255, 0.2);
  }

  .el-input-number__decrease:hover:not(.is-disabled):not(.is-without-controls) {
    border-right-color: var(--primary-color);
  }

  .el-tabs__nav {
    padding-left: 10px;
  }

  .el-tabs__item {
    color: var(--text-secondary);
    font-size: 14px;
    transition: all 0.3s ease;
  }

  .el-tabs__item.is-active {
    color: var(--color-primary);
  }

  .el-tabs__active-bar {
    background-color: var(--color-primary);
  }

  /* 响应式设计 */
  @media (max-width: 768px) {
    .settings-page {
      margin: 0;
      border-radius: 0;
      padding: 15px;
    }

    .header h1 {
      font-size: 24px;
    }

    .settings-sections {
      grid-template-columns: 1fr;
      padding-right: 0;
    }

    .setting-section {
      padding: 15px;
      margin-right: 0;
    }

    .setting-section h2 {
      font-size: 18px;
    }

    .el-form label {
      font-size: 14px;
    }

    .el-button {
      width: 100%;
      margin-right: 0;
      margin-bottom: 10px;
    }
  }

  @media (max-width: 480px) {
    .header h1 {
      font-size: 20px;
    }

    .header p {
      font-size: 14px;
    }

    .setting-section h2 {
      font-size: 16px;
    }
  }

  /* ================= 配置中心：紧凑布局 ================= */
  /* 每个配置块独占一行，窗口变宽也不并排 */
  .settings-sections {
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
    align-items: start;
  }

  .setting-section {
    padding: 14px 16px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-color);
    box-shadow: var(--shadow-sm);
  }

  .setting-section:hover {
    transform: none;
    box-shadow: var(--shadow-sm);
  }

  .setting-section h2 {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 14px;
    font-weight: 600;
    margin: 0 0 12px;
    padding: 0 0 8px;
    border-left: none;
    border-bottom: 1px solid var(--border-color-light);
  }

  .tip-icon {
    font-size: 14px;
    color: var(--text-muted);
    cursor: help;
  }

  .compact-form :deep(.el-form-item) {
    margin-bottom: 12px;
  }

  .compact-form :deep(.el-form-item:last-child) {
    margin-bottom: 0;
  }

  .compact-form :deep(.el-form-item__content) {
    gap: 8px;
  }

  .compact-form :deep(.el-button) {
    margin-right: 0;
    flex: none;
  }

  .compact-form :deep(.el-input) {
    flex: 1;
  }

  .compact-form :deep(.el-input-number) {
    width: 150px;
    flex: none;
  }

  .compact-form .unit {
    margin: 0;
    font-size: 13px;
    color: var(--text-muted);
  }

  .key-tabs :deep(.el-tabs__header) {
    margin-bottom: 10px;
  }

  .key-tabs :deep(.el-tabs__item) {
    height: 30px;
    line-height: 30px;
    font-size: 13px;
    padding: 0 14px;
  }

  .key-upload {
    width: 100%;
  }

  .key-upload :deep(.el-upload) {
    width: 100%;
  }

  .key-upload :deep(.el-upload-dragger) {
    width: 100%;
    padding: 18px 10px;
    border-radius: var(--radius-md);
  }

  .upload-icon {
    font-size: 28px;
    color: var(--text-muted);
  }

  .upload-text {
    margin-top: 6px;
    font-size: 13px;
    color: var(--text-secondary);
  }

  .saveBtn {
    margin-top: 12px;
    text-align: left;
  }

  @media (max-width: 1100px) {
    .settings-sections {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>