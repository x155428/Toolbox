<template>
  <div class="rsa-container">
    <div class="rsa-left">
      <div class="panel-header">
        <span class="panel-title">密钥配置</span>
        <div class="key-actions">
          <el-button @click="generateKeyPair" type="primary" size="small" plain>生成密钥对</el-button>
          <el-button @click="clearKeys" type="warning" size="small" plain>清空</el-button>
        </div>
      </div>
      <div class="key-status">
        <span class="status-dot" :class="{ active: hasPublicKey }"></span>
        <span>公钥</span>
        <el-tag v-if="hasPublicKey" size="small" type="success">已配置</el-tag>
        <el-tag v-else size="small" type="info">未配置</el-tag>
      </div>
      <el-input type="textarea" v-model="publicKeyPem" :rows="showFullKey ? 5 : 2"
        placeholder="-----BEGIN PUBLIC KEY-----" resize="vertical" class="key-textarea" />
      <div class="key-status">
        <span class="status-dot" :class="{ active: hasPrivateKey }"></span>
        <span>私钥</span>
        <el-tag v-if="hasPrivateKey" size="small" type="success">已配置</el-tag>
        <el-tag v-else size="small" type="info">未配置</el-tag>
      </div>
      <el-input type="textarea" v-model="privateKeyPem" :rows="showFullKey ? 5 : 2"
        placeholder="-----BEGIN PRIVATE KEY-----" resize="vertical" class="key-textarea" />
      <el-button @click="showFullKey = !showFullKey" link size="small" class="toggle-key-btn">
        {{ showFullKey ? '收起密钥' : '展开密钥' }}
      </el-button>
    </div>

    <div class="rsa-right">
      <el-tabs v-model="activeTab" type="card" class="rsa-tabs">
        <el-tab-pane label="文本加解密" name="text">
          <div class="text-ops">
            <div class="text-col">
              <div class="col-header">
                <span>明文</span>
                <el-button @click="plaintextText = ''" link size="small" :disabled="!plaintextText">清空</el-button>
              </div>
              <el-input type="textarea" v-model="plaintextText" placeholder="输入明文内容" class="text-area" />
            </div>
            <div class="text-actions-col">
              <el-button @click="encryptText" type="primary" :disabled="!canEncrypt" :icon="ArrowRightBold" circle />
              <el-button @click="decryptText" type="danger" :disabled="!canDecrypt" :icon="ArrowLeftBold" circle />
            </div>
            <div class="text-col">
              <div class="col-header">
                <span>密文 (Base64)</span>
                <el-button @click="copyCiphertext" link size="small" :disabled="!ciphertextText">复制</el-button>
              </div>
              <el-input type="textarea" v-model="ciphertextText" placeholder="输入或粘贴 Base64 密文" class="text-area" />
            </div>
          </div>
          <div class="text-hint">
            <el-icon>
              <InfoFilled />
            </el-icon>
            <span>加密使用公钥（RSA-OAEP），解密使用私钥。RSA 单次最大加密长度约 190 字节，大文本请使用文件加密。</span>
          </div>
        </el-tab-pane>

        <el-tab-pane label="文件加解密" name="file">
          <el-upload class="file-upload" :before-upload="handleBeforeUpload" :file-list="fileList" drag>
            <el-icon class="upload-icon">
              <UploadFilled />
            </el-icon>
            <div class="upload-text">将文件拖到此处，或点击上传</div>
            <div class="upload-tip">RSA 混合加密：AES-256-GCM 加密文件，RSA-OAEP 加密 AES 密钥</div>
          </el-upload>

          <div v-if="uploadedFiles.length > 0" class="file-list">
            <div class="file-list-header">
              <span>已上传文件</span>
              <el-button @click="uploadedFiles = []" link size="small" type="danger">清空全部</el-button>
            </div>
            <div v-for="(file, index) in uploadedFiles" :key="index" class="file-item">
              <div class="file-info">
                <el-icon class="file-icon">
                  <Document />
                </el-icon>
                <div class="file-detail">
                  <div class="file-name">{{ file.name }}</div>
                  <div class="file-meta">
                    {{ formatSize(file.content.length) }}
                    <el-tag v-if="file.isEncrypted" size="small" type="success" class="enc-tag">已加密</el-tag>
                  </div>
                </div>
              </div>
              <div class="file-actions">
                <el-button @click="encryptFile(file)" type="primary" size="small"
                  :disabled="!hasPublicKey || file.isEncrypted">
                  <el-icon>
                    <Lock />
                  </el-icon>
                </el-button>
                <el-button @click="decryptFile(file)" type="danger" size="small"
                  :disabled="!hasPrivateKey || !file.isEncrypted">
                  <el-icon>
                    <Unlock />
                  </el-icon>
                </el-button>
                <el-button @click="saveFile(file)" type="success" size="small">
                  <el-icon>
                    <Download />
                  </el-icon>
                </el-button>
                <el-button @click="uploadedFiles.splice(index, 1)" type="warning" size="small">
                  <el-icon>
                    <Delete />
                  </el-icon>
                </el-button>
              </div>
            </div>
          </div>
        </el-tab-pane>
      </el-tabs>
    </div>
  </div>
</template>

<script setup>
  import { showError, showInfo, showSuccess } from '@/js/feedback.js';
import { ref, computed } from "vue";
    import {
    ArrowRightBold,
    ArrowLeftBold,
    InfoFilled,
    UploadFilled,
    Document,
    Lock,
    Unlock,
    Download,
    Delete,
  } from "@element-plus/icons-vue";

  const publicKeyPem = ref("");
  const privateKeyPem = ref("");
  const showFullKey = ref(false);
  const activeTab = ref("text");
  const plaintextText = ref("");
  const ciphertextText = ref("");
  const uploadedFiles = ref([]);
  const fileList = ref([]);

  const hasPublicKey = computed(() => publicKeyPem.value.trim().length > 0);
  const hasPrivateKey = computed(() => privateKeyPem.value.trim().length > 0);
  const canEncrypt = computed(() => hasPublicKey.value && plaintextText.value.trim().length > 0);
  const canDecrypt = computed(() => hasPrivateKey.value && ciphertextText.value.trim().length > 0);

  function formatSize(bytes) {
    if (bytes < 1024) return bytes + " B";
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + " KB";
    return (bytes / (1024 * 1024)).toFixed(1) + " MB";
  }

  function pemToArrayBuffer(pem) {
    const b64 = pem.replace(/-----[^-]+-----/g, "").replace(/\s+/g, "");
    const binary = atob(b64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }
    return bytes.buffer;
  }

  function arrayBufferToPem(buffer, type) {
    const bytes = new Uint8Array(buffer);
    let binary = "";
    for (let i = 0; i < bytes.length; i++) {
      binary += String.fromCharCode(bytes[i]);
    }
    const b64 = btoa(binary);
    const lines = b64.match(/.{1,64}/g).join("\n");
    return `-----BEGIN ${type}-----\n${lines}\n-----END ${type}-----`;
  }

  async function importPublicKey(pem) {
    const keyData = pemToArrayBuffer(pem);
    return crypto.subtle.importKey(
      "spki",
      keyData,
      { name: "RSA-OAEP", hash: "SHA-256" },
      false,
      ["encrypt"]
    );
  }

  async function importPrivateKey(pem) {
    const keyData = pemToArrayBuffer(pem);
    return crypto.subtle.importKey(
      "pkcs8",
      keyData,
      { name: "RSA-OAEP", hash: "SHA-256" },
      false,
      ["decrypt"]
    );
  }

  async function generateKeyPair() {
    try {
      const keyPair = await crypto.subtle.generateKey(
        { name: "RSA-OAEP", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" },
        true,
        ["encrypt", "decrypt"]
      );
      const pubBuf = await crypto.subtle.exportKey("spki", keyPair.publicKey);
      const privBuf = await crypto.subtle.exportKey("pkcs8", keyPair.privateKey);
      publicKeyPem.value = arrayBufferToPem(pubBuf, "PUBLIC KEY");
      privateKeyPem.value = arrayBufferToPem(privBuf, "PRIVATE KEY");
      showFullKey.value = true;
      showSuccess("RSA-2048 密钥对已生成！");
    } catch (e) {
      console.error(e);
      showError("密钥对生成失败！");
    }
  }

  function clearKeys() {
    publicKeyPem.value = "";
    privateKeyPem.value = "";
    showInfo("密钥已清空");
  }

  function copyCiphertext() {
    if (!ciphertextText.value) return;
    navigator.clipboard.writeText(ciphertextText.value).then(() => {
      showSuccess("已复制到剪贴板");
    }).catch(() => {
      showError("复制失败");
    });
  }

  async function encryptText() {
    try {
      const publicKey = await importPublicKey(publicKeyPem.value.trim());
      const encoded = new TextEncoder().encode(plaintextText.value);
      const encrypted = await crypto.subtle.encrypt({ name: "RSA-OAEP" }, publicKey, encoded);
      const bytes = new Uint8Array(encrypted);
      let binary = "";
      for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
      ciphertextText.value = btoa(binary);
      showSuccess("文本加密成功！");
    } catch (e) {
      console.error(e);
      showError("加密失败，请检查公钥和明文内容！");
    }
  }

  async function decryptText() {
    try {
      const privateKey = await importPrivateKey(privateKeyPem.value.trim());
      const binary = atob(ciphertextText.value);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
      const decrypted = await crypto.subtle.decrypt({ name: "RSA-OAEP" }, privateKey, bytes);
      plaintextText.value = new TextDecoder().decode(decrypted);
      showSuccess("文本解密成功！");
    } catch (e) {
      console.error(e);
      showError("解密失败，请检查私钥和密文格式！");
    }
  }

  async function handleBeforeUpload(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        uploadedFiles.value.push({
          name: file.name,
          content: new Uint8Array(reader.result),
          isEncrypted: false,
        });
        showSuccess(`文件 ${file.name} 已上传`);
        resolve(false);
      };
      reader.onerror = () => {
        showError(`无法读取文件 ${file.name}`);
        reject(false);
      };
      reader.readAsArrayBuffer(file);
    });
  }

  async function encryptFile(file) {
    try {
      const publicKey = await importPublicKey(publicKeyPem.value.trim());
      const aesKey = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt"]);
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const encryptedContent = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, aesKey, file.content);
      const rawAesKey = await crypto.subtle.exportKey("raw", aesKey);
      const encryptedAesKey = await crypto.subtle.encrypt({ name: "RSA-OAEP" }, publicKey, rawAesKey);

      const header = new Uint8Array(4);
      new DataView(header.buffer).setUint32(0, encryptedAesKey.byteLength, true);
      file.content = new Uint8Array([...header, ...new Uint8Array(encryptedAesKey), ...iv, ...new Uint8Array(encryptedContent)]);
      file.name = `${file.name}.rsaenc`;
      file.isEncrypted = true;
      showSuccess(`文件加密成功`);
    } catch (e) {
      console.error(e);
      showError("文件加密失败，请检查公钥！");
    }
  }

  async function decryptFile(file) {
    try {
      const privateKey = await importPrivateKey(privateKeyPem.value.trim());
      const data = file.content;
      const keyLen = new DataView(data.buffer, data.byteOffset).getUint32(0, true);
      const encryptedAesKey = data.slice(4, 4 + keyLen);
      const iv = data.slice(4 + keyLen, 4 + keyLen + 12);
      const encryptedContent = data.slice(4 + keyLen + 12);
      const rawAesKey = await crypto.subtle.decrypt({ name: "RSA-OAEP" }, privateKey, encryptedAesKey);
      const aesKey = await crypto.subtle.importKey("raw", rawAesKey, { name: "AES-GCM" }, false, ["decrypt"]);
      const decrypted = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, aesKey, encryptedContent);
      file.content = new Uint8Array(decrypted);
      file.name = file.name.replace(/\.rsaenc$/, "");
      file.isEncrypted = false;
      showSuccess(`文件解密成功`);
    } catch (e) {
      console.error(e);
      showError("文件解密失败，请检查私钥！");
    }
  }

  function saveFile(file) {
    const blob = new Blob([file.content]);
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = file.name;
    link.click();
    URL.revokeObjectURL(link.href);
    showSuccess(`文件 ${file.name} 已保存`);
  }
</script>

<style scoped>
  .rsa-container {
    display: flex;
    gap: var(--space-md);
    height: 100%;
    min-height: 0;
    padding: var(--space-md);
    box-sizing: border-box;
  }

  .rsa-left {
    width: 280px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-sm);
    padding: var(--space-md);
    background: var(--bg-muted);
    border-radius: var(--radius-md);
    border: 1px solid var(--border-color-light);
    overflow-y: auto;
  }

  .panel-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: var(--space-xs);
  }

  .panel-title {
    font-size: var(--font-size-lg);
    font-weight: var(--font-weight-bold);
    color: var(--text-main);
  }

  .key-actions {
    display: flex;
    gap: var(--space-xs);
  }

  .key-status {
    display: flex;
    align-items: center;
    gap: var(--space-sm);
    font-size: var(--font-size-sm);
    color: var(--text-secondary);
    margin-top: var(--space-xs);
  }

  .status-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--border-color);
    transition: background var(--transition-base);
  }

  .status-dot.active {
    background: var(--color-success);
    box-shadow: 0 0 4px var(--color-success);
  }

  .key-textarea :deep(.el-textarea__inner) {
    font-family: "Cascadia Code", "Fira Code", monospace;
    font-size: var(--font-size-sm);
    line-height: 1.4;
  }

  .toggle-key-btn {
    align-self: center;
    color: var(--text-muted);
    font-size: var(--font-size-sm);
  }

  .rsa-right {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-color-light);
    border-radius: var(--radius-md);
    overflow: hidden;
  }

  .rsa-tabs {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .rsa-tabs :deep(.el-tabs__header) {
    margin: 0;
    background: var(--bg-muted);
    border-bottom: 1px solid var(--border-color-light);
  }

  .rsa-tabs :deep(.el-tabs__content) {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: var(--space-md);
  }

  .rsa-tabs :deep(.el-tab-pane) {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .text-ops {
    display: flex;
    gap: var(--space-md);
    flex: 1;
    min-height: 0;
  }

  .text-col {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-sm);
  }

  .col-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    color: var(--text-secondary);
  }

  .text-actions-col {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: var(--space-sm);
    flex-shrink: 0;
  }

  .text-area {
    flex: 1;
    min-height: 0;
  }

  .text-area :deep(.el-textarea__inner) {
    height: 100% !important;
    font-family: "Cascadia Code", "Fira Code", monospace;
    font-size: var(--font-size-sm);
    line-height: 1.5;
    resize: none;
  }

  .text-hint {
    display: flex;
    align-items: flex-start;
    gap: var(--space-sm);
    padding: var(--space-sm) var(--space-md);
    margin-top: var(--space-sm);
    background: var(--color-primary-light);
    border-radius: var(--radius-sm);
    font-size: var(--font-size-sm);
    color: var(--text-secondary);
    line-height: 1.5;
  }

  .text-hint .el-icon {
    margin-top: 2px;
    flex-shrink: 0;
    color: var(--color-primary);
  }

  .file-upload {
    margin-bottom: var(--space-md);
  }

  .file-upload :deep(.el-upload-dragger) {
    padding: var(--space-lg) var(--space-md);
    border-color: var(--border-color);
    border-radius: var(--radius-md);
    transition: border-color var(--transition-base);
  }

  .file-upload :deep(.el-upload-dragger:hover) {
    border-color: var(--color-primary);
  }

  .upload-icon {
    font-size: 36px;
    color: var(--text-muted);
    margin-bottom: var(--space-sm);
  }

  .upload-text {
    color: var(--text-secondary);
    font-size: var(--font-size-base);
    margin-bottom: var(--space-xs);
  }

  .upload-tip {
    color: var(--text-muted);
    font-size: var(--font-size-sm);
  }

  .file-list {
    display: flex;
    flex-direction: column;
    gap: var(--space-sm);
  }

  .file-list-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: var(--font-size-base);
    font-weight: var(--font-weight-medium);
    color: var(--text-main);
    padding-bottom: var(--space-xs);
    border-bottom: 1px solid var(--border-color-light);
  }

  .file-item {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: var(--space-sm) var(--space-md);
    border: 1px solid var(--border-color-light);
    border-radius: var(--radius-md);
    transition: background var(--transition-base);
  }

  .file-item:hover {
    background: var(--bg-hover);
  }

  .file-info {
    display: flex;
    align-items: center;
    gap: var(--space-sm);
    min-width: 0;
  }

  .file-icon {
    font-size: 20px;
    color: var(--color-primary);
    flex-shrink: 0;
  }

  .file-detail {
    min-width: 0;
  }

  .file-name {
    font-size: var(--font-size-base);
    color: var(--text-main);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 280px;
  }

  .file-meta {
    font-size: var(--font-size-sm);
    color: var(--text-muted);
    display: flex;
    align-items: center;
    gap: var(--space-sm);
  }

  .enc-tag {
    transform: scale(0.85);
    transform-origin: left center;
  }

  .file-actions {
    display: flex;
    gap: var(--space-xs);
    flex-shrink: 0;
  }
</style>