<template>
  <div class="aes-container">
    <div class="aes-left">
      <div class="panel-header">
        <span class="panel-title">密钥配置</span>
      </div>
      <div class="key-status">
        <span class="status-dot" :class="{ active: hasKey }"></span>
        <span>密钥</span>
        <el-tag v-if="customKey" size="small" type="success">自定义</el-tag>
        <el-tag v-else size="small" type="info">默认</el-tag>
      </div>
      <el-input v-model="customKey" placeholder="留空使用默认密钥" clearable class="key-input" />
      <div class="key-info">
        <span>{{ keySizeLabel }}，{{ keyLengthHint }}</span>
      </div>
      <div class="key-actions">
        <el-button @click="generateRandomKey" type="primary" size="small" plain>生成随机密钥</el-button>
        <el-button @click="customKey = ''" type="warning" size="small" plain>清空</el-button>
      </div>

      <div class="divider"></div>
      <div class="section-title">加密模式</div>
      <el-select v-model="aesMode" class="config-select">
        <el-option label="AES-GCM" value="AES-GCM" />
        <el-option label="AES-CBC" value="AES-CBC" />
        <el-option label="AES-CTR" value="AES-CTR" />
        <el-option label="AES-CFB" value="AES-CFB" />
        <el-option label="AES-OFB" value="AES-OFB" />
        <el-option label="AES-ECB" value="AES-ECB" />
      </el-select>

      <div class="section-title">密钥长度</div>
      <el-radio-group v-model="keySize" class="key-size-group">
        <el-radio-button :value="128">128</el-radio-button>
        <el-radio-button :value="192">192</el-radio-button>
        <el-radio-button :value="256">256</el-radio-button>
      </el-radio-group>

      <div class="section-title">IV / Nonce</div>
      <div class="iv-row">
        <el-select v-model="ivSource" class="iv-source-select">
          <el-option label="随机生成" value="random" />
          <el-option label="手动输入" value="manual" />
        </el-select>
      </div>
      <el-input
        v-if="ivSource === 'manual'"
        v-model="manualIv"
        :placeholder="'Hex格式，' + ivLengthBytes + '字节（' + (ivLengthBytes * 2) + '位Hex）'"
        clearable
        class="key-input"
      />
      <div v-if="ivSource === 'random' && lastIvHex" class="iv-display">
        <div class="iv-display-label">
          <span>上次生成的IV (Hex)</span>
          <el-button @click="copyIv" link size="small">复制</el-button>
        </div>
        <div class="iv-display-value">{{ lastIvHex }}</div>
      </div>
      <div v-if="aesMode === 'AES-ECB'" class="ecb-hint">ECB 模式无需 IV</div>

      <div class="section-title" v-if="aesMode !== 'AES-GCM'">填充方式</div>
      <el-select v-if="aesMode !== 'AES-GCM'" v-model="paddingMode" class="config-select">
        <el-option label="PKCS7" value="Pkcs7" />
        <el-option label="ZeroPadding" value="ZeroPadding" />
        <el-option label="NoPadding" value="NoPadding" />
      </el-select>

      <div class="section-title">输出格式</div>
      <el-radio-group v-model="outputFormat" class="key-size-group">
        <el-radio-button value="base64">Base64</el-radio-button>
        <el-radio-button value="hex">Hex</el-radio-button>
      </el-radio-group>
    </div>

    <div class="aes-right">
      <el-tabs v-model="activeTab" type="card" class="aes-tabs">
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
                <span>密文 ({{ outputFormat === 'base64' ? 'Base64' : 'Hex' }})</span>
                <el-button @click="copyCiphertext" link size="small" :disabled="!ciphertextText">复制</el-button>
              </div>
              <el-input type="textarea" v-model="ciphertextText" placeholder="输入或粘贴密文" class="text-area" />
            </div>
          </div>
          <div class="text-hint">
            <el-icon><InfoFilled /></el-icon>
            <span>{{ modeHint }}</span>
          </div>
        </el-tab-pane>

        <el-tab-pane label="文件加解密" name="file">
          <el-upload class="file-upload" :before-upload="handleBeforeUpload" :file-list="fileList" drag>
            <el-icon class="upload-icon"><UploadFilled /></el-icon>
            <div class="upload-text">将文件拖到此处，或点击上传</div>
            <div class="upload-tip">支持任意文件格式，加密后添加 .enc 后缀</div>
          </el-upload>

          <div v-if="uploadedFiles.length > 0" class="file-list">
            <div class="file-list-header">
              <span>已上传文件</span>
              <el-button @click="uploadedFiles = []" link size="small" type="danger">清空全部</el-button>
            </div>
            <div v-for="(file, index) in uploadedFiles" :key="index" class="file-item">
              <div class="file-info">
                <el-icon class="file-icon"><Document /></el-icon>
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
                  :disabled="!hasKey || file.isEncrypted">
                  <el-icon><Lock /></el-icon>
                </el-button>
                <el-button @click="decryptFile(file)" type="danger" size="small"
                  :disabled="!hasKey || !file.isEncrypted">
                  <el-icon><Unlock /></el-icon>
                </el-button>
                <el-button @click="saveFileToDirectory(file)" type="success" size="small">
                  <el-icon><Download /></el-icon>
                </el-button>
                <el-button @click="uploadedFiles.splice(index, 1)" type="warning" size="small">
                  <el-icon><Delete /></el-icon>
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
  import { showError, showSuccess } from '@/js/feedback.js';
import { ref, computed } from "vue";
    import CryptoJS from "crypto-js";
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

  const customKey = ref("");
  const activeTab = ref("text");
  const plaintextText = ref("");
  const ciphertextText = ref("");
  const uploadedFiles = ref([]);
  const fileList = ref([]);

  const aesMode = ref("AES-CBC");
  const keySize = ref(256);
  const ivSource = ref("random");
  const manualIv = ref("");
  const lastIvHex = ref("");
  const outputFormat = ref("base64");
  const paddingMode = ref("Pkcs7");

  const keyBytes = computed(() => Number(keySize.value) / 8);
  const keySizeLabel = computed(() => `AES-${keySize.value}`);
  const keyLengthHint = computed(() => `${keyBytes.value}字节/${keySize.value}位`);
  const ivLengthBytes = computed(() => {
    if (aesMode.value === "AES-GCM") return 12;
    return 16;
  });
  const modeHint = computed(() => {
    const ivLen = ivLengthBytes.value;
    const mode = aesMode.value;
    if (mode === "AES-GCM") return `AES-GCM：${ivLen}字节 IV + 认证标签 + 密文，认证加密，防篡改。`;
    if (mode === "AES-ECB") return `AES-ECB：无 IV，每块独立加密，适合小数据，不推荐大量数据。`;
    return `AES-${mode.split("-")[1]}：${ivLen}字节 IV + 密文，填充 ${paddingMode.value}。`;
  });

  const hasKey = computed(() => customKey.value.trim().length > 0 || true);
  const canEncrypt = computed(() => plaintextText.value.trim().length > 0);
  const canDecrypt = computed(() => ciphertextText.value.trim().length > 0);

  function formatSize(bytes) {
    if (bytes < 1024) return bytes + " B";
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + " KB";
    return (bytes / (1024 * 1024)).toFixed(1) + " MB";
  }

  function getCryptoJSKey() {
    const key = customKey.value.trim();
    const expectedLen = keyBytes.value;
    if (key) {
      if (key.length !== expectedLen) {
        showError(`密钥必须是 ${expectedLen} 位字符（${keySize.value}位）！`);
        return null;
      }
      return CryptoJS.enc.Utf8.parse(key);
    }
    const defaultKey = "0123456789abcdef0123456789abcdef";
    return CryptoJS.enc.Utf8.parse(defaultKey.slice(0, expectedLen));
  }

  function getWebCryptoKey() {
    const key = customKey.value.trim();
    const expectedLen = keyBytes.value;
    if (key) {
      if (key.length !== expectedLen) {
        showError(`密钥必须是 ${expectedLen} 位字符（${keySize.value}位）！`);
        return null;
      }
      return new TextEncoder().encode(key);
    }
    const defaultKey = "0123456789abcdef0123456789abcdef";
    return new TextEncoder().encode(defaultKey.slice(0, expectedLen));
  }

  function getCryptoJSMode() {
    const map = {
      "AES-CBC": CryptoJS.mode.CBC,
      "AES-CTR": CryptoJS.mode.CTR,
      "AES-CFB": CryptoJS.mode.CFB,
      "AES-OFB": CryptoJS.mode.OFB,
      "AES-ECB": CryptoJS.mode.ECB,
    };
    return map[aesMode.value];
  }

  function getCryptoJSPadding() {
    const map = {
      "Pkcs7": CryptoJS.pad.Pkcs7,
      "ZeroPadding": CryptoJS.pad.ZeroPadding,
      "NoPadding": CryptoJS.pad.NoPadding,
    };
    return map[paddingMode.value];
  }

  function getIv() {
    const len = ivLengthBytes.value;
    if (ivSource.value === "manual") {
      const hex = manualIv.value.trim();
      if (hex.length !== len * 2) {
        showError(`IV 需要 ${len * 2} 位Hex字符（${len}字节），当前 ${hex.length} 位`);
        return null;
      }
      return CryptoJS.enc.Hex.parse(hex);
    }
    const randomBytes = CryptoJS.lib.WordArray.random(len);
    lastIvHex.value = CryptoJS.enc.Hex.stringify(randomBytes);
    return randomBytes;
  }

  function getIvBytes() {
    const len = ivLengthBytes.value;
    if (ivSource.value === "manual") {
      const hex = manualIv.value.trim();
      if (hex.length !== len * 2) {
        showError(`IV 需要 ${len * 2} 位Hex字符（${len}字节），当前 ${hex.length} 位`);
        return null;
      }
      const bytes = new Uint8Array(len);
      for (let i = 0; i < len; i++) {
        bytes[i] = parseInt(hex.substr(i * 2, 2), 16);
      }
      return bytes;
    }
    return crypto.getRandomValues(new Uint8Array(len));
  }

  function buildAlgorithm(iv) {
    const mode = aesMode.value;
    if (mode === "AES-GCM") return { name: "AES-GCM", iv };
    if (mode === "AES-CBC") return { name: "AES-CBC", iv };
    return { name: "AES-CTR", counter: iv, length: 64 };
  }

  function bytesToHex(bytes) {
    return Array.from(bytes).map(b => b.toString(16).padStart(2, "0")).join("");
  }

  function hexToBytes(hex) {
    const bytes = new Uint8Array(hex.length / 2);
    for (let i = 0; i < bytes.length; i++) {
      bytes[i] = parseInt(hex.substr(i * 2, 2), 16);
    }
    return bytes;
  }

  function generateRandomKey() {
    const len = keyBytes.value;
    const chars = "0123456789abcdef";
    let result = "";
    for (let i = 0; i < len; i++) {
      result += chars[Math.floor(Math.random() * 16)];
    }
    customKey.value = result;
    showSuccess(`${keySize.value}位随机密钥已生成`);
  }

  function copyCiphertext() {
    if (!ciphertextText.value) return;
    navigator.clipboard.writeText(ciphertextText.value).then(() => {
      showSuccess("已复制到剪贴板");
    }).catch(() => {
      showError("复制失败");
    });
  }

  function copyIv() {
    if (!lastIvHex.value) return;
    navigator.clipboard.writeText(lastIvHex.value).then(() => {
      showSuccess("IV 已复制到剪贴板");
    }).catch(() => {
      showError("复制失败");
    });
  }

  function encryptWithCryptoJS(wordArray) {
    const key = getCryptoJSKey();
    if (!key) return null;
    const iv = aesMode.value === "AES-ECB" ? undefined : getIv();
    if (iv === null) return null;

    const encrypted = CryptoJS.AES.encrypt(wordArray, key, {
      iv,
      mode: getCryptoJSMode(),
      padding: getCryptoJSPadding(),
    });

    const ciphertextWA = encrypted.ciphertext;
    const ivHex = iv ? CryptoJS.enc.Hex.stringify(iv) : "";
    const cipherHex = CryptoJS.enc.Hex.stringify(ciphertextWA);
    const combined = ivHex + cipherHex;

    if (outputFormat.value === "hex") return combined;
    return CryptoJS.enc.Hex.parse(combined).toString(CryptoJS.enc.Base64);
  }

  function decryptWithCryptoJS(cipherStr) {
    const key = getCryptoJSKey();
    if (!key) return null;

    let cipherHex;
    if (outputFormat.value === "hex") {
      cipherHex = cipherStr.trim();
    } else {
      cipherHex = CryptoJS.enc.Hex.stringify(CryptoJS.enc.Base64.parse(cipherStr.trim()));
    }

    const ivLen = ivLengthBytes.value;
    const hasIv = aesMode.value !== "AES-ECB";
    const ivHex = hasIv ? cipherHex.slice(0, ivLen * 2) : "";
    const dataHex = hasIv ? cipherHex.slice(ivLen * 2) : cipherHex;
    const iv = hasIv ? CryptoJS.enc.Hex.parse(ivHex) : undefined;
    const ciphertextWA = CryptoJS.enc.Hex.parse(dataHex);

    const cipherParams = CryptoJS.lib.CipherParams.create({ ciphertext: ciphertextWA });
    const decrypted = CryptoJS.AES.decrypt(cipherParams, key, {
      iv,
      mode: getCryptoJSMode(),
      padding: getCryptoJSPadding(),
    });

    return decrypted.toString(CryptoJS.enc.Utf8);
  }

  function encryptText() {
    const key = getCryptoJSKey();
    if (!key || plaintextText.value === "") {
      showError("明文为空或密钥错误！");
      return;
    }

    try {
      if (aesMode.value === "AES-GCM") {
        encryptTextGCM();
      } else {
        const wordArray = CryptoJS.enc.Utf8.parse(plaintextText.value);
        const result = encryptWithCryptoJS(wordArray);
        if (result !== null) {
          ciphertextText.value = result;
          showSuccess("文本加密成功！");
        }
      }
    } catch (error) {
      console.error("加密失败：", error);
      showError("文本加密失败：" + error.message);
    }
  }

  function encryptTextGCM() {
    const key = getWebCryptoKey();
    if (!key) return;
    const iv = getIvBytes();
    if (!iv) return;

    lastIvHex.value = bytesToHex(iv);
    crypto.subtle.importKey("raw", key, { name: "AES-GCM" }, false, ["encrypt"])
      .then(cryptoKey => crypto.subtle.encrypt({ name: "AES-GCM", iv }, cryptoKey, new TextEncoder().encode(plaintextText.value)))
      .then(encrypted => {
        const combined = new Uint8Array([...iv, ...new Uint8Array(encrypted)]);
        if (outputFormat.value === "hex") {
          ciphertextText.value = bytesToHex(combined);
        } else {
          ciphertextText.value = btoa(String.fromCharCode(...combined));
        }
        showSuccess("文本加密成功！");
      })
      .catch(error => {
        console.error("GCM加密失败：", error);
        showError("文本加密失败：" + error.message);
      });
  }

  function decryptText() {
    if (!ciphertextText.value.trim()) {
      showError("密文为空！");
      return;
    }

    try {
      if (aesMode.value === "AES-GCM") {
        decryptTextGCM();
      } else {
        const result = decryptWithCryptoJS(ciphertextText.value);
        if (result) {
          plaintextText.value = result;
          showSuccess("文本解密成功！");
        } else {
          showError("文本解密失败，请检查密钥和密文！");
        }
      }
    } catch (error) {
      console.error("解密失败：", error);
      showError("文本解密失败：" + error.message);
    }
  }

  function decryptTextGCM() {
    const key = getWebCryptoKey();
    if (!key) return;

    try {
      let data;
      if (outputFormat.value === "hex") {
        data = hexToBytes(ciphertextText.value.trim());
      } else {
        const binary = atob(ciphertextText.value.trim());
        data = new Uint8Array(binary.split("").map(c => c.charCodeAt(0)));
      }
      const iv = data.slice(0, 12);
      const encryptedContent = data.slice(12);

      crypto.subtle.importKey("raw", key, { name: "AES-GCM" }, false, ["decrypt"])
        .then(cryptoKey => crypto.subtle.decrypt({ name: "AES-GCM", iv }, cryptoKey, encryptedContent))
        .then(decrypted => {
          plaintextText.value = new TextDecoder().decode(decrypted);
          showSuccess("文本解密成功！");
        })
        .catch(error => {
          console.error("GCM解密失败：", error);
          showError("文本解密失败：" + error.message);
        });
    } catch (error) {
      showError("文本解密失败，请检查密钥和密文格式！");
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
        showSuccess(`文件 ${file.name} 已上传！`);
        resolve(false);
      };
      reader.onerror = () => {
        showError(`无法读取文件 ${file.name}`);
        reject(false);
      };
      reader.readAsArrayBuffer(file);
    });
  }

  function uint8ToWordArray(u8) {
    const words = [];
    for (let i = 0; i < u8.length; i += 4) {
      words.push(
        ((u8[i] || 0) << 24) |
        ((u8[i + 1] || 0) << 16) |
        ((u8[i + 2] || 0) << 8) |
        ((u8[i + 3] || 0))
      );
    }
    return CryptoJS.lib.WordArray.create(words, u8.length);
  }

  function wordArrayToUint8(wordArray) {
    const words = wordArray.words;
    const sigBytes = wordArray.sigBytes;
    const u8 = new Uint8Array(sigBytes);
    for (let i = 0; i < sigBytes; i++) {
      u8[i] = (words[i >>> 2] >>> (24 - (i % 4) * 8)) & 0xff;
    }
    return u8;
  }

  async function encryptFile(file) {
    const key = getCryptoJSKey();
    if (!key) return;

    try {
      if (aesMode.value === "AES-GCM") {
        await encryptFileGCM(file);
        return;
      }

      const iv = aesMode.value === "AES-ECB" ? undefined : getIv();
      if (iv === null) return;

      const wordArray = uint8ToWordArray(file.content);
      const encrypted = CryptoJS.AES.encrypt(wordArray, key, {
        iv,
        mode: getCryptoJSMode(),
        padding: getCryptoJSPadding(),
      });

      const ivHex = iv ? CryptoJS.enc.Hex.stringify(iv) : "";
      const cipherHex = CryptoJS.enc.Hex.stringify(encrypted.ciphertext);
      const combinedHex = ivHex + cipherHex;
      const combinedBytes = hexToBytes(combinedHex);

      file.content = combinedBytes;
      file.name = `${file.name}.enc`;
      file.isEncrypted = true;
      showSuccess(`文件加密成功！`);
    } catch (error) {
      console.error("加密失败：", error);
      showError(`文件加密失败：` + error.message);
    }
  }

  async function encryptFileGCM(file) {
    const key = getWebCryptoKey();
    if (!key) return;
    const iv = getIvBytes();
    if (!iv) return;

    lastIvHex.value = bytesToHex(iv);
    const cryptoKey = await crypto.subtle.importKey("raw", key, { name: "AES-GCM" }, false, ["encrypt"]);
    const encryptedContent = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, cryptoKey, file.content);

    file.content = new Uint8Array([...iv, ...new Uint8Array(encryptedContent)]);
    file.name = `${file.name}.enc`;
    file.isEncrypted = true;
    showSuccess(`文件加密成功！`);
  }

  async function decryptFile(file) {
    const key = getCryptoJSKey();
    if (!key) return;

    try {
      if (aesMode.value === "AES-GCM") {
        await decryptFileGCM(file);
        return;
      }

      const ivLen = ivLengthBytes.value;
      const hasIv = aesMode.value !== "AES-ECB";
      const ivHex = hasIv ? bytesToHex(file.content.slice(0, ivLen)) : "";
      const dataBytes = hasIv ? file.content.slice(ivLen) : file.content;
      const iv = hasIv ? CryptoJS.enc.Hex.parse(ivHex) : undefined;

      const dataWA = uint8ToWordArray(dataBytes);
      const cipherParams = CryptoJS.lib.CipherParams.create({ ciphertext: dataWA });
      const decrypted = CryptoJS.AES.decrypt(cipherParams, key, {
        iv,
        mode: getCryptoJSMode(),
        padding: getCryptoJSPadding(),
      });

      file.content = wordArrayToUint8(decrypted);
      file.name = file.name.replace(/\.enc$/, "");
      file.isEncrypted = false;
      showSuccess(`文件解密成功！`);
    } catch (error) {
      console.error("解密失败：", error);
      showError(`文件解密失败：` + error.message);
    }
  }

  async function decryptFileGCM(file) {
    const key = getWebCryptoKey();
    if (!key) return;

    const iv = file.content.slice(0, 12);
    const encryptedContent = file.content.slice(12);
    const cryptoKey = await crypto.subtle.importKey("raw", key, { name: "AES-GCM" }, false, ["decrypt"]);
    const decryptedContent = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, cryptoKey, encryptedContent);

    file.content = new Uint8Array(decryptedContent);
    file.name = file.name.replace(/\.enc$/, "");
    file.isEncrypted = false;
    showSuccess(`文件解密成功！`);
  }

  async function saveFileToDirectory(file) {
    try {
      const blob = new Blob([file.content], {
        type: file.isEncrypted ? "application/octet-stream" : "text/plain",
      });
      const link = document.createElement("a");
      link.href = URL.createObjectURL(blob);
      link.download = file.name;
      link.click();
      URL.revokeObjectURL(link.href);
      showSuccess(`文件 ${file.name} 已保存！`);
    } catch (error) {
      console.error("保存文件失败：", error.message);
      showError(`保存文件失败，请检查或重试！`);
    }
  }

  function deleteFile(index) {
    uploadedFiles.value.splice(index, 1);
    showSuccess("文件已删除！");
  }
</script>

<style scoped>
  .aes-container {
    display: flex;
    gap: var(--space-md);
    height: 100%;
    min-height: 0;
    padding: var(--space-md);
    box-sizing: border-box;
  }

  .aes-left {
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

  .section-title {
    font-size: var(--font-size-sm);
    font-weight: var(--font-weight-medium);
    color: var(--text-secondary);
    margin-top: var(--space-xs);
  }

  .divider {
    height: 1px;
    background: var(--border-color-light);
    margin: var(--space-xs) 0;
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
    background: var(--color-success);
    transition: background var(--transition-base);
  }

  .status-dot.active {
    background: var(--color-success);
    box-shadow: 0 0 4px var(--color-success);
  }

  .key-input {
    margin-top: var(--space-xs);
  }

  .key-info {
    font-size: var(--font-size-sm);
    color: var(--text-muted);
  }

  .key-actions {
    display: flex;
    gap: var(--space-sm);
    margin-top: var(--space-xs);
  }

  .config-select {
    width: 100%;
  }

  .key-size-group {
    width: 100%;
  }

  .key-size-group :deep(.el-radio-button__inner) {
    width: 100%;
  }

  .iv-row {
    display: flex;
    gap: var(--space-sm);
  }

  .iv-source-select {
    flex: 1;
  }

  .iv-display {
    background: var(--bg-subtle, #f5f5f5);
    border: 1px solid var(--border-color-light);
    border-radius: var(--radius-sm);
    padding: var(--space-sm);
    font-size: var(--font-size-sm);
  }

  .iv-display-label {
    display: flex;
    justify-content: space-between;
    align-items: center;
    color: var(--text-muted);
    margin-bottom: var(--space-xs);
  }

  .iv-display-value {
    font-family: "Cascadia Code", "Fira Code", monospace;
    color: var(--text-main);
    word-break: break-all;
    line-height: 1.4;
  }

  .ecb-hint {
    font-size: var(--font-size-sm);
    color: var(--text-muted);
    font-style: italic;
  }

  .aes-right {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-color-light);
    border-radius: var(--radius-md);
    overflow: hidden;
  }

  .aes-tabs {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .aes-tabs :deep(.el-tabs__header) {
    margin: 0;
    background: var(--bg-muted);
    border-bottom: 1px solid var(--border-color-light);
  }

  .aes-tabs :deep(.el-tabs__content) {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: var(--space-md);
  }

  .aes-tabs :deep(.el-tab-pane) {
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
