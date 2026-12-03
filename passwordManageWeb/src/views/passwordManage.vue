<template>
  <div class="container">
    <!-- 工具栏 -->
    <div class="toolbar">
      <div class="toolbar-left">
        <el-button type="primary" :icon="Plus" @click="handleAdd">添加</el-button>
        <el-button type="danger" plain :icon="Delete" :disabled="selectedRows.length === 0"
          @click="handleDelete">删除</el-button>
        <el-button :icon="Refresh" @click="refresh">刷新</el-button>
        <el-divider direction="vertical" />
        <el-button :icon="Upload" @click="handleImport">导入</el-button>
        <el-button :icon="Download" @click="handleExportAll">全量导出</el-button>
      </div>
      <div class="toolbar-right">
        <el-input v-model="queryParams.userName" placeholder="搜索用户名" clearable class="search-input"
          @keyup.enter="userNameSearch()">
          <template #prefix>
            <el-icon>
              <Search />
            </el-icon>
          </template>
        </el-input>
        <el-button :icon="Filter" :plain="!isAdvQuery" :type="isAdvQuery ? 'primary' : ''"
          @click="isAdvQuery = !isAdvQuery">高级搜索</el-button>
      </div>
    </div>

    <!-- 表格 + 分页 -->
    <div class="table-card">
      <div class="table-body">
        <el-table :data="tableData" height="100%" stripe border @selection-change="handleSelectionChange">
          <el-table-column type="selection" width="46" resizable />
          <el-table-column prop="appName" label="应用名" min-width="160" resizable show-overflow-tooltip>
            <template #default="scope">
              <span class="app-name">{{ scope.row.appName }}</span>
            </template>
          </el-table-column>
          <el-table-column prop="username" label="用户名" min-width="140" resizable show-overflow-tooltip />
          <el-table-column label="密码" min-width="150" resizable show-overflow-tooltip>
            <template #default="scope">
              <span v-if="scope.row.inputType === 'password'" class="secret-text">{{ scope.row.password }}</span>
              <el-button v-else-if="scope.row.inputType === 'keyFile'" link type="primary" size="small"
                @click="handleDownloadKeyFile(scope.row.id)">下载密钥文件</el-button>
            </template>
          </el-table-column>
          <el-table-column prop="url" label="URL" min-width="180" resizable show-overflow-tooltip />
          <el-table-column prop="notes" label="备注" min-width="140" resizable show-overflow-tooltip />
          <el-table-column prop="tags" label="标签" width="130" resizable show-overflow-tooltip />
          <el-table-column prop="strength" label="强度" width="90" resizable>
            <template #default="scope">
              <el-tag v-if="scope.row.strength" :type="strengthTagType(scope.row.strength)" size="small"
                effect="plain" round>
                {{ scope.row.strength }}
              </el-tag>
              <span v-else class="empty-cell">—</span>
            </template>
          </el-table-column>
          <el-table-column label="操作" width="130" fixed="right" align="center" resizable>
            <template #default="scope">
              <el-button link type="primary" size="small" @click="handleEditItem(scope.row)">编辑</el-button>
              <el-button v-if="scope.row.inputType === 'password'" link type="primary" size="small"
                @click="copyToClipboard(scope.row.password)">复制</el-button>
            </template>
          </el-table-column>
        </el-table>
      </div>
      <div class="table-footer">
        <el-pagination :current-page="queryParams.page" :page-size="queryParams.pageSize" :total="total"
          layout="total,sizes,prev, pager, next,jumper" background @size-change="handleSizeChange"
          @current-change="handlePageChange" />
      </div>
    </div>

    <!-- 弹出框 -->
    <el-dialog v-model="isModalVisible" @close="resetForm" width="560px" class="record-dialog">
      <template #header>
        <div class="dialog-header">
          <span class="dialog-title">{{ form.id ? '编辑密码记录' : '添加密码记录' }}</span>
          <el-button size="small" @click="toggleAllEncryption">{{ allEncrypted ? '取消全加密' : '一键全加密' }}</el-button>
        </div>
      </template>
      <el-form :model="form" ref="addform" label-width="120px" label-position="left">
        <el-form-item label="应用名">
          <div style="display: flex; align-items: center;">
            <el-input v-model="form.appName" />
            <el-checkbox v-model="form.isAppNameEncrypted" style="margin-left: 10px;">加密</el-checkbox>
          </div>
        </el-form-item>
        <el-form-item label="用户名">
          <div style="display: flex; align-items: center;">
            <el-input v-model="form.username" />
            <el-checkbox v-model="form.isUsernameEncrypted" style="margin-left: 10px;">加密</el-checkbox>
          </div>
        </el-form-item>

        <!-- 切换密码和密钥文件 -->
        <el-form-item label="密码或密钥文件">
          <div class="toggle-buttons">
            <el-segmented v-model="form.inputType"
              :options="[{ label: '密码', value: 'password' }, { label: '密钥文件', value: 'keyFile' }]" />
            <el-tooltip content="密钥或密码字段作为私密数据必须加密，不可选择！" placement="top">
              <span class="field-hint">密码/密钥字段强制加密</span>
            </el-tooltip>
          </div>
        </el-form-item>

        <!-- 密码输入框 -->
        <el-form-item v-if="form.inputType === 'password'" label="密码">
          <div style="display: flex; align-items: center; gap: 10px; width: 100%;">
            <el-input v-model="form.password" type="password" placeholder="输入密码" show-password style="flex: 1;" />
            <el-button type="primary" size="small" @click="showGeneratePasswordDialog">生成密码</el-button>
          </div>
        </el-form-item>

        <!-- 密码生成配置弹窗 -->
        <el-dialog v-model="isGeneratePasswordDialogVisible" title="生成密码" width="400px">
          <div style="padding: 20px;">
            <div style="margin-bottom: 20px;">
              <label style="display: block; margin-bottom: 10px;">密码长度: {{ passwordLength }}</label>
              <el-slider v-model="passwordLength" :min="6" :max="32" show-stops />
            </div>
            <div style="margin-bottom: 20px;">
              <label style="display: block; margin-bottom: 10px;">字符集选择:</label>
              <div style="display: flex; flex-direction: column; gap: 10px;">
                <el-checkbox v-model="includeUppercase">包含大写字母 (A-Z)</el-checkbox>
                <el-checkbox v-model="includeLowercase">包含小写字母 (a-z)</el-checkbox>
                <el-checkbox v-model="includeNumbers">包含数字 (0-9)</el-checkbox>
                <el-checkbox v-model="includeSpecialChars">包含特殊字符 (!@#$%^&*)</el-checkbox>
              </div>
            </div>
            <div style="display: flex; justify-content: space-between; margin-top: 30px;">
              <el-button @click="isGeneratePasswordDialogVisible = false">取消</el-button>
              <el-button type="primary" @click="generatePassword">生成密码</el-button>
            </div>
          </div>
        </el-dialog>

        <!-- 密钥文件上传框 -->
        <el-form-item v-if="form.inputType === 'keyFile'" label="浏览">
          <el-upload action="''" :limit="1" :before-upload="handleBeforeUpload" v-model="form.keyFile"
            :show-file-list="false">
            <el-button type="primary">上传密钥文件</el-button>
          </el-upload>
        </el-form-item>

        <el-form-item label="URL">
          <div style="display: flex; align-items: center;">
            <el-input v-model="form.url" />
            <el-checkbox v-model="form.isUrlEncrypted" style="margin-left: 10px;">加密</el-checkbox>
          </div>
        </el-form-item>

        <el-form-item label="备注">
          <div style="display: flex; align-items: center;">
            <el-mention v-model="form.notes" type="textarea" />
            <el-checkbox v-model="form.isNotesEncrypted" style="margin-left: 10px;">加密</el-checkbox>
          </div>
        </el-form-item>

        <el-form-item label="标签">
          <div style="display: flex; align-items: center;">
            <el-select v-model="form.tags" placeholder="选择标签" filterable allow-create style="width:150px" clearable>
              <el-option label="浏览器" value="浏览器" />
              <el-option label="银行卡" value="银行卡" />
              <el-option label="QQ" value="QQ" />
              <el-option label="微信" value="微信" />
              <el-option label="手机号" value="手机号" />
              <el-option label="身份证" value="身份证" />
              <el-option label="生日" value="生日" />
              <el-option label="密钥" value="密钥" />
              <el-option label="证书" value="证书" />
            </el-select>
            <el-checkbox v-model="form.isTagsEncrypted" style="margin-left: 10px;">加密</el-checkbox>
          </div>
        </el-form-item>

        <span class="dialog-title">本条记录加密配置</span>
        <!-- 选择加密算法 -->
        <el-form-item label="选择加密算法">
          <el-select v-model="form.choseCrypto" @change="handleCryptoChange" placeholder="选择加密算法" style="width:380px;"
            clearable>
            <el-option label="AES-GCM" value="AES-GCM" />
            <el-option label="ChaCha20-Poly1305（待实现）" value="ChaCha20-Poly1305" />
          </el-select>
        </el-form-item>
        <el-checkbox v-if="isSymmetricEncryption&&form.choseCrypto=='AES-GCM'" @change="handleCustomKeyChange"
          v-model="keySet" style="margin-left: 10px;">使用自己的加密密钥</el-checkbox>
        <!-- 密钥输入框或文件上传 -->
        <el-form-item label="输入/上传密钥">
          <div style="display: flex; gap: 10px; align-items: center;">
            <!-- 如果选择对称加密（如 AES、ChaCha20），显示输入框 -->
            <el-input v-if="isSymmetricEncryption" v-model="form.key" :disabled="keySet"
              placeholder="输入密钥HEX，例如：4c52f7e17bc804786377f7f27690deacc6e7453b45e11792" style="width: 370px;" />
            <!-- 如果选择非对称加密（如 RSA、ECC），显示上传组件 -->
            <!-- <el-upload v-else action="" :limit="1" :before-upload="handleKeyFileUpload" :show-file-list="false"
              style="flex: 1;">
              <el-button>上传密钥文件</el-button>
            </el-upload> -->
          </div>
        </el-form-item>

        <!--提交-->
        <el-form-item>
          <el-button type="primary" @click="handleSave">保存</el-button>
          <el-button @click="handleCancel">取消</el-button>
        </el-form-item>
      </el-form>
    </el-dialog>

    <!--高级查询表单-->
    <el-dialog class="query-form" v-model="isAdvQuery" title="高级搜索" width="600px">
      <el-form :model="queryParams" label-width="80px" @submit.native.prevent="fetchData">
        <el-row :gutter="20">
          <el-col :span="12">
            <el-form-item label="应用名">
              <el-input v-model="queryParams.appName" placeholder="输入应用名" clearable />
            </el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="用户名">
              <el-input v-model="queryParams.userName" placeholder="输入用户名" clearable />
            </el-form-item>
          </el-col>
        </el-row>
        <el-row :gutter="20">
          <el-col :span="12">
            <el-form-item label="URL">
              <el-input v-model="queryParams.url" placeholder="输入URL" clearable />
            </el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="标签">
              <el-input v-model="queryParams.tags" placeholder="多个用逗号分隔" clearable />
            </el-form-item>
          </el-col>
        </el-row>
        <el-form-item style="text-align: center; margin-top: 20px;">
          <el-button type="primary" @click="fetchData" style="width: 120px;" native-type="submit">查询</el-button>
          <el-button @click="resetAdvQuery" style="width: 120px; margin-left: 10px;">重置</el-button>
        </el-form-item>
      </el-form>
    </el-dialog>

    <!--导入弹出框-->
    <el-dialog class="import-form" v-model="isImport" title="导入记录" width="80%" :max-width="400"
      :style="{boxShadow: '0 4px 20px rgba(0, 0, 0, 0.15)'}">

      <el-form :model="importForm" label-width="80px">
        <el-form-item label="Excel文件">
          <el-upload class="importUpload" v-model:file-list="importFileList" accept=".xlsx,.xls,.csv" :limit="1"
            :before-upload="importBeforeUpload" :on-exceed="handleImportExceed" :http-request="()=>{}">
            <el-button type="primary">选择文件</el-button>
            <template #tip>
              <div class="el-upload__tip">
                仅支持上传 .xlsx 或 .xls 或 .csv 格式的文件
              </div>
            </template>
          </el-upload>
        </el-form-item>

        <el-form-item label="加密算法">
          <el-select v-model="importForm.choseCrypto" placeholder="请选择加密算法" style="width: 100%;"
            @change="handleImportCryptoChange">
            <el-option label="AES-GCM" value="AES-GCM" />
            <el-option label="ChaCha20-Poly1305（待实现）" value="ChaCha20-Poly1305" />
          </el-select>
        </el-form-item>

        <el-form-item label="密钥设置">
          <el-radio-group v-model="importForm.keySource" @change="handleImportKeySourceChange" style="width: 100%;">
            <el-radio label="custom">设置密钥</el-radio>
            <el-radio label="file">使用文件中配置密钥</el-radio>
          </el-radio-group>
        </el-form-item>

        <el-form-item label="密钥" v-if="importForm.keySource === 'custom'">
          <div style="display: flex; align-items: center;">
            <el-input v-model="importForm.key" type="text" placeholder="请输入加密密钥" style="flex: 1; margin-right: 10px;" />
            <el-checkbox v-model="importForm.autoFillMasterKey"
              @change="handleImportAutoFillKeyChange">自动填充为主密钥</el-checkbox>
          </div>
        </el-form-item>

        <el-form-item label="加密设置">
          <el-checkbox v-model="isAllImportEncrypted">全选</el-checkbox>
        </el-form-item>

        <el-form-item label="应用名">
          <el-checkbox v-model="importForm.isAppNameEncrypted">加密</el-checkbox>
        </el-form-item>

        <el-form-item label="用户名">
          <el-checkbox v-model="importForm.isUsernameEncrypted">加密</el-checkbox>
        </el-form-item>

        <el-form-item label="URL">
          <el-checkbox v-model="importForm.isUrlEncrypted">加密</el-checkbox>
        </el-form-item>

        <el-form-item label="备注">
          <el-checkbox v-model="importForm.isNotesEncrypted">加密</el-checkbox>
        </el-form-item>

        <el-form-item label="标签">
          <el-checkbox v-model="importForm.isTagsEncrypted">加密</el-checkbox>
        </el-form-item>
      </el-form>

      <template #footer>
        <span class="dialog-footer">
          <el-button @click="isImport = false">取消</el-button>
          <el-button type="primary" @click="handleImportFileUpload()">导入</el-button>
        </span>
      </template>
    </el-dialog>
  </div>
</template>

<script setup>
  import { showError, showSuccess, showWarning } from '@/js/feedback.js';
import { ref, reactive, onBeforeMount, onMounted, computed, watch } from "vue";
  import { ElButton, ElTable, ElTableColumn, ElPagination, ElDialog, ElForm, ElInput, ElSelect, ElOption, ElUpload, ElRow, ElCol, ElFormItem, ElMessageBox, ElSlider, ElCheckbox } from 'element-plus';
  import { Search, Plus, Delete, Refresh, Upload, Download, Filter } from '@element-plus/icons-vue'
  import { aesGcmEncrypt, aesGcmDecrypt } from '@/js/aesCryption.js';
  import { checkSession } from '@/js/checkSession.js';
  import { useRouter } from 'vue-router';
  import http from '@/js/http.js'
  import tools from '@/js/tools.js';
  import keyExchange from '@/js/keyExchange.js';
  import isAxiosError from 'axios';
  import { notifyApiError, notifyApiResponseError, isApiSuccess } from '@/js/apiFeedback.js';

  // 定义响应式数据，展示页设置和表格数据
  const tableData = ref([]);
  const total = ref(0); // 总数据量
  // 查询条件状态
  const queryParams = reactive({
    appName: '',
    userName: '',
    url: '',
    tags: '', // 支持逗号分隔的多个标签
    page: 1,
    pageSize: 20
  })

  // 定义加密密钥
  const userMasterAesKey = ref('');
  // 存储密钥文件的二进制内容和元信息
  const fileInfo = ref(null);

  // 存储选中的行
  const selectedRows = ref([]);

  // 是否为对称加密（AES 或 ChaCha20）
  const isSymmetricEncryption = computed(() => {
    return form.choseCrypto === "AES-GCM" || form.choseCrypto === "ChaCha20";
  });

  // 是否全加密
  const allEncrypted = ref(false);

  // 高级查询组件显示
  const isAdvQuery = ref(false);
  // 导入对话框显示
  const isImport = ref(false);

  const router = useRouter();
  const isModalVisible = ref(false); // 控制弹出框的显示
  const keySet = ref(false);

  // 密码生成相关配置
  const isGeneratePasswordDialogVisible = ref(false);
  const passwordLength = ref(16);
  const includeUppercase = ref(true);
  const includeLowercase = ref(true);
  const includeNumbers = ref(true);
  const includeSpecialChars = ref(true);

  // 导入相关配置
  const importForm = reactive({
    file: null,
    choseCrypto: '',       // 选择加密算法
    keySource: 'custom',   // 密钥来源: custom(自定义), file(文件)
    autoFillMasterKey: false, // 是否自动填充为主密钥
    key: '',               // 密钥
    isAppNameEncrypted: false,
    isUsernameEncrypted: false,
    isUrlEncrypted: false,
    isNotesEncrypted: false,
    isTagsEncrypted: false
  });
  const importFileList = ref([]);

  // 计算属性：检查是否所有加密字段都已选中
  const isAllImportEncrypted = computed({
    get: () => {
      return importForm.isAppNameEncrypted &&
        importForm.isUsernameEncrypted &&
        importForm.isUrlEncrypted &&
        importForm.isNotesEncrypted &&
        importForm.isTagsEncrypted;
    },
    set: (value) => {
      importForm.isAppNameEncrypted = value;
      importForm.isUsernameEncrypted = value;
      importForm.isUrlEncrypted = value;
      importForm.isNotesEncrypted = value;
      importForm.isTagsEncrypted = value;
    }
  });

  // 处理Excel导入
  const handleImport = async () => {

    // 检查AES密钥是否配置
    if (!userMasterAesKey.value) {
      showError('密钥未配置，功能不可用！');
      return;
    }
    // 打开导入框
    isImport.value = true;
  };

  // 初始化模板
  const initialForm = {
    appName: '',               // 应用名
    isAppNameEncrypted: false, // 应用名是否加密
    username: '',              // 用户名
    isUsernameEncrypted: false, // 用户名是否加密
    inputType: 'password',     // 密码或密钥文件类型（'password' 或 'keyFile'）
    password: '',              // 密码
    keyFile: null,               // 密钥文件
    url: '',                   // URL
    isUrlEncrypted: false,     // URL是否加密
    notes: '',                 // 备注
    isNotesEncrypted: false,   // 备注是否加密
    tags: '',                  // 标签
    isTagsEncrypted: false,    // 标签是否加密
    choseCrypto: '',       // 选择加密算法
    key: '',                  // 密钥
  }
  // 定义表单数据
  const form = reactive({ ...initialForm })

  // 一键全加密逻辑
  const toggleAllEncryption = () => {
    allEncrypted.value = !allEncrypted.value;
    form.isAppNameEncrypted = allEncrypted.value;
    form.isUsernameEncrypted = allEncrypted.value;
    form.isUrlEncrypted = allEncrypted.value;
    form.isNotesEncrypted = allEncrypted.value;
    form.isTagsEncrypted = allEncrypted.value;
  };



  const handleCancel = () => {
    isModalVisible.value = false;
    allEncrypted.value = false;
    resetForm();
  };

  // 点击添加按钮,显示弹出框
  const handleAdd = () => {
    resetForm();
    isModalVisible.value = true;
  };

  //点击删除按钮
  const handleDelete = async () => {
    if (selectedRows.value.length === 0) {
      showWarning('请选择要删除的记录')
      return;
    }
    // 弹窗二次确认（用户取消时 confirm 会 reject，这里直接返回）
    const confirmResult = await ElMessageBox.confirm('确认删除选中的记录吗？', '删除确认', {
      confirmButtonText: '确定',
      cancelButtonText: '取消',
      type: 'warning'
    }).catch(() => null);
    if (!confirmResult) {
      return;
    }

    const ids = selectedRows.value.map(row => row.id);

    try {
      const response = await http.post("/deleteRecords", { ids });
      if (isApiSuccess(response)) {
        showSuccess('删除成功')
        fetchData(queryParams.page, queryParams.pageSize);
      } else {
        await notifyApiResponseError(response, '删除失败，请稍后重试');
      }
    } catch (error) {
      await notifyApiError(error, '删除失败，请稍后重试');
    }
  };

  // 刷新
  const refresh = () => {
    // 刷新查询条件
    queryParams.appName = '';
    queryParams.userName = '';
    queryParams.url = '';
    queryParams.tags = '';
    // 刷新表格数据
    fetchData(queryParams.page, queryParams.pageSize);
    showSuccess('刷新成功')

  };

  //操作编辑项
  const handleEditItem = (row) => {
    console.log("编辑项:", row);
    // 打开编辑弹窗
    isModalVisible.value = true;
    // 填充表单数据
    Object.assign(form, row);

  };

  // 显示密码生成弹窗
  const showGeneratePasswordDialog = () => {
    isGeneratePasswordDialogVisible.value = true;
  };

  // 生成密码函数
  const generatePassword = () => {
    // 验证至少选择了一个字符集
    if (!includeUppercase.value && !includeLowercase.value && !includeNumbers.value && !includeSpecialChars.value) {
      showWarning('请至少选择一个字符集')
      return;
    }

    // 定义字符集
    let charset = '';
    const uppercaseChars = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';
    const lowercaseChars = 'abcdefghijklmnopqrstuvwxyz';
    const numberChars = '0123456789';
    const specialChars = '!@#$%^&*()_+-=[]{}|;:,.<>?';

    // 根据选择添加字符集
    if (includeUppercase.value) charset += uppercaseChars;
    if (includeLowercase.value) charset += lowercaseChars;
    if (includeNumbers.value) charset += numberChars;
    if (includeSpecialChars.value) charset += specialChars;

    // 生成密码
    let password = '';
    for (let i = 0; i < passwordLength.value; i++) {
      const randomIndex = Math.floor(Math.random() * charset.length);
      password += charset[randomIndex];
    }

    // 检查密码是否包含所选字符集的至少一个字符
    let isValid = true;
    if (includeUppercase.value && !/[A-Z]/.test(password)) isValid = false;
    if (includeLowercase.value && !/[a-z]/.test(password)) isValid = false;
    if (includeNumbers.value && !/[0-9]/.test(password)) isValid = false;
    if (includeSpecialChars.value && !/[^A-Za-z0-9]/.test(password)) isValid = false;

    // 如果不满足条件，重新生成
    if (!isValid) {
      generatePassword();
      return;
    }

    // 设置密码并关闭弹窗
    form.password = password;
    isGeneratePasswordDialogVisible.value = false;
    showSuccess('密码生成成功')
  };

  //操作复制项
  const copyToClipboard = async (text) => {
    try {
      await navigator.clipboard.writeText(text);
      showSuccess('已复制到剪贴板')
    }
    catch (error) {
      showError('复制失败')
    }
  };

  //分页页码点击
  const handlePageChange = (page) => {
    queryParams.page = page;
    fetchData(page, queryParams.pageSize); // 根据页码请求数据
  };

  // 分页大小变化
  const handleSizeChange = (size) => {
    queryParams.pageSize = size; // 更新分页大小
    fetchData(queryParams.page, queryParams.pageSize); // 重新加载数据
  };

  // 密钥状态变化时的逻辑
  const handleCustomKeyChange = (checked) => {
    if (checked) {
      // 选中时设置默认密钥
      form.key = userMasterAesKey.value;
    } else {
      // 取消选中时清空密钥
      form.key = '';
    }
  };

  // 加密算法选择变化时的逻辑
  const handleCryptoChange = (value) => {
    // 如果选择了算法，且算法不是AES-GCM或ChaCha20，弹出提示
    if (value && value !== 'AES-GCM' && value !== 'ChaCha20-Poly1305') {
      alert("该加密算法暂未实现！"); // 设置默认密钥
      value = '';
      // 取消选择的算法
      form.choseCrypto = '';
    }
  };

  // 导入时加密算法选择变化时的逻辑
  const handleImportCryptoChange = (value) => {
    // 如果选择了算法，且算法不是AES-GCM或ChaCha20，弹出提示
    if (value && value !== 'AES-GCM' && value !== 'ChaCha20-Poly1305') {
      alert("该加密算法暂未实现！"); // 设置默认密钥
      value = '';
      // 取消选择的算法
      importForm.choseCrypto = '';
    }
  };

  // 导入时密钥来源选择变化时的逻辑
  const handleImportKeySourceChange = () => {
    // 重置自动填充选项
    importForm.autoFillMasterKey = false;

    if (importForm.keySource === 'custom') {
      // 使用自定义密钥时，保留当前密钥
      // 可以选择是否自动填充，由用户决定
    } else if (importForm.keySource === 'file') {
      // 使用文件密钥时，清空输入框和自动填充选项
      importForm.key = '';
    }
  };

  // 导入时自动填充主密钥选择变化时的逻辑
  const handleImportAutoFillKeyChange = (checked) => {
    if (checked) {
      // 选中时填充用户主密钥
      importForm.key = userMasterAesKey.value;
      // 确保密钥来源为自定义
      importForm.keySource = 'custom';
    } else {
      // 取消选中时清空密钥
      importForm.key = '';
    }
  };

  const resetForm = () => {
    // 清除所有已有属性
    Object.keys(form).forEach(key => delete form[key])
    // 赋值初始模板，深拷贝避免引用污染
    Object.assign(form, JSON.parse(JSON.stringify(initialForm)))
  };

  onMounted(() => {
    fetchData(queryParams.page, queryParams.pageSize);

    //aes密钥，测试使用
    //const userMasterAesKey = "c81ca881b2340b509b23258066e67056f0e07ff54ecfb4dedf5b20c0ae5a70a1"
    // 从本地加载密钥
    userMasterAesKey.value = localStorage.getItem('aesKey');
    if (userMasterAesKey.value === null) {
      console.log("本地未找到 AES 密钥。");
    } else {
      console.log("从本地加载的 AES 密钥:", userMasterAesKey.value);
      const aesKeyArrayBuffer = tools.hexToArrayBuffer(userMasterAesKey.value);
      const aesKeyUint8Array = new Uint8Array(aesKeyArrayBuffer);
      const aesKeyBase64 = btoa(String.fromCharCode(...aesKeyUint8Array));
      console.log("Base64 编码后的 AES 密钥:", aesKeyBase64);
    }
  });

  // 密码强度标签配色
  const strengthTagType = (value) => {
    if (value.includes('非常弱')) return 'danger';
    if (value.includes('弱')) return 'warning';
    if (value.includes('非常强')) return 'success';
    if (value.includes('强')) return 'success';
    return 'info';
  };

  // 处理表格选中行变化
  const handleSelectionChange = (selection) => {
    selectedRows.value = selection;
  };


  // 数据请求函数
  const fetchData = async () => {
    const params = {
      page: queryParams.page,
      pageSize: queryParams.pageSize,
    };
    // 按需添加条件
    if (queryParams.appName) params.appName = queryParams.appName;
    if (queryParams.userName) params.userName = queryParams.userName;
    if (queryParams.url) params.url = queryParams.url;
    if (queryParams.tags) {
      // 将 tags 数组转换为逗号分隔的字符串
      params.tags = queryParams.tags.split(',').filter(t => t.trim()).join(',');
    }
    try {
      // 从后端 API 获取分页数据
      const res = await http.get("/queryData", { params: params });
      // HTTP 200 但业务失败时，统一提取后端 message 提示
      if (!isApiSuccess(res)) {
        await notifyApiResponseError(res, '查询失败，请稍后重试');
        return;
      }
      const data = res.data.data;
      // 检查 data 是否为空
      if (!data || !data.data || !Array.isArray(data.data)) {
        showWarning('未获取到有效数据')
        isAdvQuery.value = false;
        tableData.value = [];
        total.value = 0;
        return;
      }

      // 遍历所有数据记录
      for (const [key, record] of Object.entries(data.data)) {
        // 处理 strength 字段
        if (record.strength) {
          record.strength = record.strength.valid ? '' : record.strength.String || '';
        }

        if (userMasterAesKey.value) {
          try {
            let algo = null;
            let datakey = null;
            if (record.choseCrypto) {
              // 解密获取加密算法
              const decryptedAlgoBuf = await decryptPassword(record.choseCrypto, userMasterAesKey.value);
              algo = new TextDecoder().decode(decryptedAlgoBuf);
              // 将解密后的值赋值回record对象
              record.choseCrypto = algo;
            }
            if (record.key) {
              // 解密获取数据密钥
              const decryptedDataKeyBuf = await decryptPassword(record.key, userMasterAesKey.value);
              datakey = new TextDecoder().decode(decryptedDataKeyBuf);
              // 将解密后的值赋值回record对象
              record.key = datakey;
            }

            // 若提供了 AES 密钥，则进行解密
            if (algo && datakey) {
              for (const [fieldKey, fieldValue] of Object.entries(record)) {
                if (fieldKey === 'choseCrypto' || fieldKey === 'key') {
                  continue;
                }
                if (typeof fieldValue === 'string' && fieldValue.startsWith('{') && fieldValue.endsWith('}')) {
                  const passwdArray = await decryptPassword(fieldValue, datakey);
                  // 解析数据
                  record[fieldKey] = new TextDecoder().decode(passwdArray);
                }
              }
            }
          } catch (error) {
            console.log(`解析出错:`, record.dataKey);
          }
        }


      }
      isAdvQuery.value = false;
      // 赋值给表格绑定数据
      tableData.value = data.data;
      total.value = data.total;
    } catch (error) {
      await notifyApiError(error, '查询失败，请稍后重试');
      return;
    }
  };


  //需要存储的密钥文件上传前处理文件，读取文件信息并记录
  const handleBeforeUpload = async (file) => {
    // 获取文件元信息
    const { name, size, type } = file;
    // 读取文件内容并计算哈希
    const reader = new FileReader();
    const fileHash = await calculateFileHash(file);
    console.log(size, type, name, fileHash, file.type);
    // 读取文件内容为二进制
    reader.onload = (event) => {
      const binaryData = event.target.result; // ArrayBuffer 类型的二进制数据
      console.log("密钥文件读取成功，二进制内容：", binaryData);
      // 将文件的元信息和二进制内容保存到变量中
      fileInfo.value = {
        name: file.name,         // 文件名
        size: file.size,         // 文件大小
        type: file.type || 'unknown',  // 文件类型（如果为空，则标记为 'unknown'）
        content: binaryData,     // 文件的二进制数据（ArrayBuffer）
        fileHash: fileHash,  //源文件hash
      };
      console.log('文件信息:', fileInfo.value);
    }
    // 读取失败时触发的回调
    reader.onerror = (event) => {
      console.error("文件读取失败:", event.target.error); // 错误信息
      alert("文件读取失败，请检查文件格式或文件内容！");
    };

    // 读取文件进度时触发的回调，调试用
    reader.onprogress = (event) => {
      if (event.lengthComputable) {
        const percent = (event.loaded / event.total) * 100;
        console.log(`文件读取进度: ${percent.toFixed(2)}%`);
      }
    };
    await reader.readAsArrayBuffer(file);
    return false;
  };

  const beforeFileUpload = (file) => {
    const isValid = ['application/x-pem-file', 'application/x-zip-compressed'].includes(file.type);
    if (!isValid) {
      this.$message.error('请上传有效的密钥文件（.key或.zip）。');
    }
    return isValid;
  };

  // 计算文件的哈希值（SHA-256）
  const calculateFileHash = (file) => {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = async (event) => {
        const buffer = event.target.result;
        const hashBuffer = await crypto.subtle.digest('SHA-256', buffer);
        const hashArray = Array.from(new Uint8Array(hashBuffer));
        const hashHex = hashArray.map(byte => byte.toString(16).padStart(2, '0')).join('');
        resolve(hashHex);
      };
      reader.onerror = reject;
      reader.readAsArrayBuffer(file);
    });
  };


  // 保存新增数据
  const handleSave = async () => {
    // 检查AES密钥是否为空，没密钥不给用
    if (!userMasterAesKey.value) {
      showError("密钥未配置，功能不可用！")
      return;
    }

    // 创建变量保存数据
    var saveData = { ...form };
    console.log('表单数据:', saveData);
    if (!saveData.appName && !saveData.username && !saveData.password && !saveData.keyFile && !saveData.url && !saveData.notes && (!saveData.tags || saveData.tags.length === 0)) {
      alert("数据为空！请填写数据！");
      return;
    }
    // 该记录加密密钥是否配置
    if (!saveData.key) {
      showError("该记录加密密钥未配置，功能不可用！")
      return;
    }
    //获取密码类型，如果为文件类型，合并数据
    if (saveData.inputType === "keyFile") {
      saveData.password = null;
      if (fileInfo.value && fileInfo.value.content) {
        saveData.keyFile = {
          name: fileInfo.value.name,
          size: fileInfo.value.size,
          type: fileInfo.value.type,
          content: fileInfo.value.content,
          fileHash: fileInfo.value.fileHash,
        };
      }
    }

    // 处理最终的表单数据，发送请求、更新状态等
    //console.log('合并后未加密表单数据:', saveData);
    //1、遍历数据，查找加密字段
    for (const key of Object.keys(saveData)) {
      if (key.startsWith('is') && key.endsWith('Encrypted')) {
        const fieldName = key.replace(/^is(.*)Encrypted$/, '$1'); // 提取字段名
        const fieldNameWithLowerFirstLetter = fieldName.charAt(0).toLowerCase() + fieldName.slice(1); // 首字母小写
        const isEncrypted = saveData[key]; // 获取加密标识（true 或 false）
        const fieldValue = saveData[fieldNameWithLowerFirstLetter]; // 获取实际字段值

        // 如果加密标识为 true
        if (isEncrypted) {
          // 如果字段值不为空，执行加密，目前用的AES-GCM，后期可调整为对应加密算法
          if (fieldValue && fieldValue.trim() !== '') {
            const dataEncryptedResult = await aesGcmEncrypt(fieldValue, saveData.key);
            saveData[fieldNameWithLowerFirstLetter] = {
              iv: dataEncryptedResult.iv,
              data: dataEncryptedResult.data,
            };

          }
        }
      }

      // 处理嵌套的 keyFile 对象（可以根据需求加密某些属性）
      if (key === 'keyFile' && saveData[key] && saveData[key].content) {
        const file = saveData[key];
        if (file.content) {
          const fileContentEncryptedResult = await aesGcmEncrypt(file.content, saveData.key);
          file.content = {
            iv: fileContentEncryptedResult.iv,
            data: fileContentEncryptedResult.data,
          };
        }
      }
    }
    if (saveData.password != null) {
      // 密码加密
      // 如果有选择加密方式，则使用选择的加密方式和密钥加密密码
      // 否则使用默认的 AES-GCM 加密方式和用户主密钥加密
      const pwdEncrypted = await aesGcmEncrypt(saveData.password, saveData.key);
      saveData.password = {
        iv: pwdEncrypted.iv,
        data: pwdEncrypted.data,
      }
    }

    //主密钥加密加密算法和加密密钥
    const choseEncrypted = await aesGcmEncrypt(saveData.choseCrypto, userMasterAesKey.value);
    saveData.choseCrypto = {
      iv: choseEncrypted.iv,
      data: choseEncrypted.data,
    }
    const keyEncrypted = await aesGcmEncrypt(saveData.key, userMasterAesKey.value);
    saveData.key = {
      iv: keyEncrypted.iv,
      data: keyEncrypted.data,
    }

    // 2. JSON 序列化
    const jsonData = JSON.stringify(saveData);
    const tmpAesKey = await keyExchange.getAesKey();
    // 3. AES 加密 JSON 数据
    const encryptedData = await aesGcmEncrypt(jsonData, tmpAesKey);
    // 4. 发送 AES 加密后的数据到后端 API
    try {
      const response = await http.post("/saveSecret", {
        iv: encryptedData.iv,        // Base64 编码的 IV
        encryptedData: encryptedData.data  // Base64 编码的加密数据
      }, {
        headers: {
          'Content-Type': 'application/json'
        }
      });
      if (!isApiSuccess(response)) {
        await notifyApiResponseError(response, '数据保存失败，请稍后重试');
        fetchData(queryParams.page, queryParams.pageSize);
        return;
      }
      resetForm();
      isModalVisible.value = false;
      allEncrypted.value = false;
      keySet.value = false;
      fetchData(queryParams.page, queryParams.pageSize);
      showSuccess("数据保存成功")
    } catch (error) {
      isModalVisible.value = false;
      allEncrypted.value = false;
      keySet.value = false;
      resetForm();
      await notifyApiError(error, '数据保存失败，请稍后重试');
      fetchData(queryParams.page, queryParams.pageSize);
    }
  };


  //检查session是否过期 
  onBeforeMount(async () => {
    const isLogin = await checkSession();
    if (!isLogin) {
      router.push('/');
    }
  })

  // 解密数据记录函数
  // json字符串(iv  data) 返回明文
  // key参数可选，如果不提供则使用默认的aesKeyTest.value
  const decryptPassword = async (encryptedPassword, key = null) => {
    // 确定使用的密钥
    const usedKey = key || userMasterAesKey.value;
    // 如果密钥为空，则返回
    if (!usedKey) {
      showError('无主密钥无法解密')
      return;
    }
    const decryptedPasswd = await aesGcmDecrypt(encryptedPassword, usedKey);
    return decryptedPasswd;
  }


  // 用户名搜索
  const userNameSearch = async () => {
    // fetchData 内部已统一处理并提示错误，这里不再重复弹窗
    await fetchData();
  };

  const resetAdvQuery = () => {
    queryParams.appName = '';
    queryParams.userName = '';
    queryParams.url = '';
    queryParams.tags = '';
    fetchData();
  };


  const handleDownloadKeyFile = async (id) => {
    // 获取本地密钥
    const aesKey = localStorage.getItem('aesKey');
    if (userMasterAesKey.value == '' || userMasterAesKey.value == null || aesKey == undefined || aesKey == '') {
      showError('无主密钥不可用')
      return;
    }
    try {
      const response = await http.get("/downloadKeyFile", {
        params: {
          id: id
        },
      });

      // 检查响应状态
      if (response.data.code !== 200) {
        showError(`下载失败: ${response.data.message || '未知错误'}`)
        return;
      }

      // 从返回包中获取数据
      const keyFileJson = response.data.data.key_file;
      if (!keyFileJson) {
        showError('未找到密钥文件数据')
        return;
      }
      const crypto = response.data.data.chose_encrypt;
      const cryptoKey = response.data.data.key;

      // 解析key_file为JSON对象
      const parsedKeyFile = JSON.parse(keyFileJson);

      // 获取文件名和内容
      const keyFileName = parsedKeyFile.name;
      const keyFileContent = parsedKeyFile.content;

      // 处理文件内容 - 如果是对象，转换为JSON字符串
      let keyFileContentJson;
      if (typeof keyFileContent === 'object' && keyFileContent !== null) {
        keyFileContentJson = JSON.stringify(keyFileContent);
      } else {
        keyFileContentJson = keyFileContent;
      }

      // 获取解密算法和密钥
      const choseCrypto = await decryptPassword(crypto, userMasterAesKey.value);
      const decryptAlgo = new TextDecoder().decode(choseCrypto);
      const key = await decryptPassword(cryptoKey, userMasterAesKey.value);
      const decryptKey = new TextDecoder().decode(key);

      // 解密文件内容
      const keyFileContentDecrypted = await decryptPassword(keyFileContentJson, decryptKey);

      // 创建Blob并下载
      const blob = new Blob([keyFileContentDecrypted], { type: 'application/octet-stream' });
      const url = window.URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = keyFileName;
      document.body.appendChild(a);
      a.click();
      showSuccess("文件下载成功")
      window.URL.revokeObjectURL(url);
      document.body.removeChild(a);
    } catch (error) {
      console.error('下载密钥文件失败:', error);
      await notifyApiError(error, '下载密钥文件失败，请稍后重试');
    }
  }


  // 解析excel文件为 JSON
  const parseExcelFile = async (file) => {
    const data = await file.arrayBuffer();
    const uint8Array = new Uint8Array(data);
    const fileExtension = file.name.split('.').pop().toLowerCase();

    // xlsx 体积较大且只在导入表格时用到，动态加载，避免拖入首屏
    const xlsxModule = await import('xlsx');
    const XLSX = xlsxModule.default || xlsxModule;

    let workbook;
    switch (fileExtension) {
      case 'xlsx':
        workbook = XLSX.read(uint8Array, { type: 'array' });
      case 'xls':
        if (!isLikelyUTF8(uint8Array)) {
          try {
            workbook = XLSX.read(uint8Array, {
              type: 'array',
              codepage: 936 // GBK代码页
            });
          } catch (e) {
            console.warn('GBK代码页读取失败，尝试默认方式');
            workbook = XLSX.read(uint8Array, { type: 'array' });
          }
        }
        break;
      case 'csv':
        const decodedText = await decodeCSV(uint8Array);
        workbook = XLSX.read(decodedText, { type: 'string' });
        break;
    }
    const sheetName = workbook.SheetNames[0];
    const worksheet = workbook.Sheets[sheetName];
    const rows = XLSX.utils.sheet_to_json(worksheet);

    // 暴力点，全字段强制 string，可能会导致数据丢失
    const normalized = rows.map(row => {
      const newRow = {};
      for (const key in row) {
        newRow[key] = row[key] != null ? String(row[key]) : "";
      }
      return newRow;
    });

    return normalized;
  };

  const importBeforeUpload = (file) => {
    importForm.file = file;
    return file;
  }
  // 解析CSV文件为字符串，根据是否为UTF-8编码选择不同的解码器
  const decodeCSV = async (uint8Array) => {
    const gbkDecoder = new TextDecoder('gbk');
    const utf8Decoder = new TextDecoder('utf-8');
    const isUtf8 = isLikelyUTF8(uint8Array);
    if (isUtf8) {
      return utf8Decoder.decode(uint8Array);
    } else {
      return gbkDecoder.decode(uint8Array);
    }
  }

  // 检查是否为UTF-8编码，通过尝试解码为UTF-8来判断，不一定精确
  const isLikelyUTF8 = (uint8Array, chunkSize = 4096) => {
    // 检查是否为空数据，空数据视为UTF-8
    if (uint8Array.length === 0) return true; // 空数据视为UTF-8

    // 创建UTF-8的编解码器，设置fatal:true以确保遇到无效序列时抛出异常
    const utf8Decoder = new TextDecoder('utf-8', { fatal: true });

    // 以4096字节为分块进行检测，使用stream选项处理跨分块的多字节字符
    let offset = 0;
    try {
      // 循环检测每个分块是否为有效的UTF-8
      while (offset < uint8Array.length) {
        // 计算当前分块的结束位置
        const end = Math.min(offset + chunkSize, uint8Array.length);
        // 获取当前分块
        const chunk = uint8Array.slice(offset, end);
        // 判断是否是最后一个分块
        const isFinalChunk = (end === uint8Array.length);
        // 解码当前分块，如果遇到无效序列会抛出异常
        // 对于非最后一个分块，设置stream: true以正确处理跨分块的多字节字符
        utf8Decoder.decode(chunk, { stream: !isFinalChunk });
        // 更新偏移量，准备检测下一个分块
        offset = end;
      }
      // 如果所有分块都解码成功，说明是有效的UTF-8
      return true;
    } catch (error) {
      // 任何一个分块解码失败，说明不是有效的UTF-8
      return false;
    }
  }

  const handleImportExceed = (files) => {
    const file = files[0];
    importForm.file = file;
    importFileList.value = [
      { name: file.name, raw: file }
    ];
  }

  const handleImportFileUpload = async () => {
    try {
      const file = importForm.file;
      // 检查文件类型
      const allowedTypes = ['.xlsx', '.xls', '.csv'];
      const fileExtension = file.name.split('.').pop().toLowerCase();
      if (!allowedTypes.includes('.' + fileExtension)) {
        showError('请上传Excel、CSV文件')
        return false;
      }
      const jsonDatas = await parseExcelFile(file);

      // Chrome导出Excel字段映射到应用字段
      const chromeFieldMapping = {
        'name': 'appName',
        'url': 'url',
        'username': 'username',
        'password': 'password',
        'note': 'notes',
        'key': 'key' // 保留key字段用于特殊处理
      };

      // 处理Chrome导出的字段映射
      const mappedDatas = jsonDatas.map(item => {
        const mappedItem = {};
        for (const [chromeField, appField] of Object.entries(chromeFieldMapping)) {
          if (item.hasOwnProperty(chromeField)) {
            mappedItem[appField] = item[chromeField];
          }
        }
        // 保留其他可能存在的字段
        for (const [field, value] of Object.entries(item)) {
          if (!chromeFieldMapping.hasOwnProperty(field)) {
            mappedItem[field] = value;
          }
        }
        return mappedItem;
      });

      const encryptMapping = {
        isAppNameEncrypted: "appName",
        isUsernameEncrypted: "username",
        isUrlEncrypted: "url",
        isNotesEncrypted: "notes",
        isTagsEncrypted: "tags"
      };
      // 分析importForm中数据并提取需要加密的字段
      const encryptFieldSet = new Set(
        Object.entries(importForm)
          .filter(([key, value]) => value === true && encryptMapping[key])
          .map(([key]) => encryptMapping[key])
      );

      // 处理json数据的异步加密
      for (const jsonData of mappedDatas) {
        jsonData.choseCrypto = importForm.choseCrypto;
        // 确定当前记录使用的加密密钥
        let encryptionKey;
        if (importForm.keySource === 'file' && jsonData.key) {
          // 如果密钥来源于文件，且当前记录有自己的key，则使用自己的key
          encryptionKey = jsonData.key;
        } else {
          // 否则使用设置的统一密钥
          encryptionKey = importForm.key;
        }
        jsonData.key = encryptionKey;

        // 兼容导出文件里的 key_file 列：可能是 keyFile 对象，也可能是 JSON 文本
        const rawKeyFile = (jsonData.keyFile !== undefined && jsonData.keyFile !== null)
          ? jsonData.keyFile
          : jsonData.key_file;
        delete jsonData.key_file;
        let keyFileObj = null;
        if (typeof rawKeyFile === 'string') {
          const trimmed = rawKeyFile.trim();
          if (trimmed && trimmed !== 'null') {
            try {
              keyFileObj = JSON.parse(trimmed);
            } catch (e) {
              console.warn('key_file 解析失败，忽略该字段:', e);
            }
          }
        } else if (rawKeyFile && typeof rawKeyFile === 'object') {
          keyFileObj = rawKeyFile;
        }

        // 遍历对象的属性，而不是尝试迭代对象本身
        for (const field in jsonData) {
          if (encryptFieldSet.has(field) || field === "password" || field === "key" || field === "choseCrypto") {
            // 使用已导入的aesGcmEncrypt异步函数进行加密
            const cryptoTmp = await aesGcmEncrypt(jsonData[field], encryptionKey);
            // 保持加密结果为对象格式，与后端EncryptedString结构匹配
            jsonData[field] = cryptoTmp;
          }
        }
        // 密钥文件内容：导出文件里是 Base64 明文，导入时用当前记录密钥重新加密
        if (keyFileObj && keyFileObj.content && typeof keyFileObj.content === 'string') {
          const contentBuffer = tools.base64ToArrayBuffer(keyFileObj.content);
          keyFileObj.content = await aesGcmEncrypt(contentBuffer, encryptionKey);
        }
        // 规范字段，增加缺失字段
        jsonData.keyFile = keyFileObj;
        jsonData.inputType = keyFileObj ? 'keyFile' : 'password';

        // 添加后端需要的加密状态布尔字段
        jsonData.isAppNameEncrypted = encryptFieldSet.has('appName');
        jsonData.isUsernameEncrypted = encryptFieldSet.has('username');
        jsonData.isUrlEncrypted = encryptFieldSet.has('url');
        jsonData.isNotesEncrypted = encryptFieldSet.has('notes');// notes和tag导出文件里没有，为了适配数据结构
        jsonData.isTagsEncrypted = encryptFieldSet.has('tags');
      }
      //console.log(mappedDatas);
      // 发送到接口importByFile
      const response = await importByFile(mappedDatas);
      if (response.code === 200) {
        showSuccess("导入成功")
        //关闭弹窗
        isImport.value = false;
        // 清空文件列表
        importFileList.value = [];
        // 清空表单数据
        importForm.file = null;
        importForm.keySource = 'file';
        importForm.choseCrypto = 'AES-GCM';
        importForm.key = '';
        importForm.file = null;
        importForm.isAppNameEncrypted = false;
        importForm.isUsernameEncrypted = false;
        importForm.isUrlEncrypted = false;
        importForm.isNotesEncrypted = false;
        importForm.isTagsEncrypted = false;
        // 刷新
        refresh();
      } else {
        showError(response.msg || "导入失败")
      }
      return true;
    } catch (error) {
      console.error('导入文件解析失败:', error);
      await notifyApiError(error, '导入文件解析失败，请稍后重试');
      return false;
    }
  }

  const importByFile = async (jsonDatas) => {
    try {
      const jsonData = JSON.stringify(jsonDatas);
      // 交换密钥
      const tmpAesKey = await keyExchange.getAesKey();
      // AES 加密 JSON 数据
      const encryptedData = await aesGcmEncrypt(jsonData, tmpAesKey);
      const response = await http.post('/importByFile', {
        iv: encryptedData.iv,        // Base64 编码的 IV
        encryptedData: encryptedData.data  // Base64 编码的加密数据
      }, {
        headers: {
          'Content-Type': 'application/json'
        }
      });
      return response.data;
    } catch (error) {
      console.error('导入文件失败:', error);
      throw error;
    }
  }

  // 从 Content-Disposition 中解析文件名，优先使用 RFC 5987 的 filename*
  const resolveDownloadFilename = (disposition) => {
    const fallback = `密码导出记录_${new Date().toISOString().slice(0, 10).replace(/-/g, '')}.xlsx`;
    if (!disposition) return fallback;
    const utf8Match = /filename\*=UTF-8''([^;]+)/i.exec(disposition);
    if (utf8Match && utf8Match[1]) {
      try {
        return decodeURIComponent(utf8Match[1].trim());
      } catch (e) {
        return fallback;
      }
    }
    const match = /filename="?([^";]+)"?/i.exec(disposition);
    return match && match[1] ? match[1].trim() : fallback;
  };

  const downloadBlob = (blob, filename) => {
    const url = window.URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    window.URL.revokeObjectURL(url);
  };

  const handleExportAll = async () => {
    try {
      const response = await http.get('/exportAll', { responseType: 'blob' });
      const blob = response.data;
      const headers = response.headers || {};
      const contentType = headers['content-type'] || headers['Content-Type'] || (blob && blob.type) || '';
      // 主密钥未配置等情况服务端返回 JSON，此时不下载文件，统一提取 message 提示
      if (contentType.indexOf('json') !== -1) {
        await notifyApiResponseError(response, '导出失败，请检查主密钥是否已配置');
        return;
      }
      const disposition = headers['content-disposition'] || headers['Content-Disposition'] || '';
      downloadBlob(blob, resolveDownloadFilename(disposition));
      showSuccess("导出成功")
    } catch (error) {
      // error.response.data 为 Blob 时由统一工具解析出 message
      await notifyApiError(error, '导出失败，请稍后重试');
    }
  }

</script>

<style scoped>
  /* 容器 */
  .container {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 12px;
    height: 100%;
    padding: 12px 14px;
  }

  /* 工具栏 */
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
    padding: 10px 12px;
    background: var(--bg-container);
    border: 1px solid var(--border-color);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
  }

  .toolbar-left,
  .toolbar-right {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .toolbar-left :deep(.el-button + .el-button),
  .toolbar-right :deep(.el-button + .el-button) {
    margin-left: 0;
  }

  .toolbar :deep(.el-divider--vertical) {
    margin: 0 2px;
  }

  .search-input {
    width: 230px;
  }

  /* 表格卡片 */
  .table-card {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-container);
    border: 1px solid var(--border-color);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
  }

  .table-body {
    flex: 1;
    min-height: 0;
  }

  .table-footer {
    display: flex;
    justify-content: flex-end;
    padding: 8px 12px;
    border-top: 1px solid var(--border-color-light);
  }

  .secret-text {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 13px;
    color: var(--text-main);
  }

  .app-name {
    color: var(--text-main);
    font-weight: 500;
  }

  .empty-cell {
    color: var(--text-muted);
  }

  /* 表格外观 */
  .table-card :deep(.el-table) {
    --el-table-border-color: var(--border-color-light);
    --el-table-header-bg-color: var(--bg-muted);
    --el-table-row-hover-bg-color: var(--bg-hover);
  }

  .table-card :deep(.el-table th.el-table__cell) {
    background: var(--bg-muted);
    color: var(--text-main);
    font-size: 13px;
    font-weight: 600;
    padding: 8px 0;
  }

  .table-card :deep(.el-table td.el-table__cell) {
    padding: 9px 0;
    font-size: 13px;
    color: var(--text-secondary);
  }

  .table-card :deep(.el-table__empty-block) {
    min-height: 200px;
  }

  .table-card :deep(.el-table__empty-text) {
    color: var(--text-muted);
  }

  /* 对话框 */
  .dialog-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .dialog-title {
    font-size: 16px;
    font-weight: 600;
    color: var(--text-main);
  }

  .field-hint {
    margin-left: 12px;
    font-size: 12px;
    color: var(--text-muted);
    cursor: help;
  }

  @media (max-width: 768px) {
    .container {
      padding: 10px;
    }

    .toolbar {
      flex-direction: column;
      align-items: stretch;
    }

    .toolbar-right {
      justify-content: space-between;
    }

    .search-input {
      width: 100%;
    }
  }



  /* Element Plus 按钮样式覆盖
  .el-button {
    transition: all 0.3s ease !important;
    border-radius: 8px !important;
  }

  .el-button--primary {
    background-color: var(--primary-color) !important;
    border-color: var(--primary-color) !important;
  }

  .el-button--primary:hover {
    background-color: var(--primary-hover) !important;
    border-color: var(--primary-hover) !important;
    transform: translateY(-1px);
    box-shadow: 0 4px 12px rgba(22, 93, 255, 0.3);
  }

  .el-button--danger {
    background-color: var(--error-color) !important;
    border-color: var(--error-color) !important;
  }

  .el-button--danger:hover {
    background-color: var(--error-hover) !important;
    border-color: var(--error-hover) !important;
  }

  .el-button--success {
    background-color: var(--success-color) !important;
    border-color: var(--success-color) !important;
  }

  .el-button--success:hover {
    background-color: var(--success-hover) !important;
    border-color: var(--success-hover) !important;
  }*/

  /* Element Plus 输入框样式覆盖 */
  .el-input__wrapper {
    border-radius: 8px !important;
    background-color: var(--bg-input) !important;
  }

  .el-input__wrapper:focus-within {
    box-shadow: 0 0 0 2px rgba(22, 93, 255, 0.2) !important;
    border-color: var(--primary-color) !important;
  }

  /* Element Plus 对话框样式覆盖（圆角由 assets/styles/elStyle.css 统一） */
  .el-dialog__header {
    background-color: var(--bg-card) !important;
    border-bottom: 1px solid var(--border-light) !important;
  }

  .el-dialog__body {
    background-color: var(--bg-secondary) !important;
    padding: 24px !important;
  }

  /* Element Plus 表单样式覆盖 */
  .el-form-item {
    margin-bottom: 20px !important;
  }

  .el-form-item__label {
    color: var(--text-primary) !important;
    font-weight: 500 !important;
  }

  /* Element Plus 选择框样式覆盖 */
  .el-select .el-input__wrapper {
    border-radius: 8px !important;
  }

  /* 高级查询表单样式 */
  .query-form .el-dialog__body {
    background-color: var(--bg-card) !important;
    padding: 24px !important;
  }

  .query-form .el-form {
    margin-bottom: 0;
  }

  .query-form .el-input__wrapper {
    border-radius: 8px !important;
    background-color: var(--bg-input) !important;
  }

  .query-form .el-form-item__label {
    color: var(--text-primary) !important;
    font-weight: 500 !important;
  }

  /* 切换按钮组样式 */
  .toggle-buttons {
    margin-bottom: 10px;
  }

  /* 加密提示样式 */
  .toggle-buttons .el-tooltip__content {
    background-color: var(--bg-secondary) !important;
    color: var(--text-primary) !important;
    border: 1px solid var(--border-light) !important;
    box-shadow: var(--shadow-medium);
  }

  /* 说明文字样式 */
  .toggle-buttons span[style*="color: red"] {
    color: var(--error-color) !important;
    font-size: 14px;
  }

  /* 响应式设计 */
  @media (max-width: 768px) {
    .el-dialog {
      width: 95% !important;
      min-width: unset !important;
      max-width: unset !important;
    }
  }

  /* 确保表单元素在小屏幕上也能正常显示 */
  @media (max-width: 480px) {
    .import-form :deep(.el-form-item__label) {
      width: 70px;
    }

    .import-form :deep(.el-form-item__content) {
      margin-left: 80px;
    }
  }
</style>

<style>
  /* 记录弹窗内部微调；圆角与关闭按钮样式由 assets/styles/elStyle.css 统一定义 */
  .record-dialog .el-dialog__header {
    padding: 14px 18px;
    margin: 0;
    border-bottom: 1px solid var(--border-color-light);
  }

  .record-dialog .el-dialog__body {
    padding: 18px 20px;
  }

  /* 让「输入框 + 加密勾选」这一行撑满可用宽度 */
  .record-dialog .el-form-item__content>div {
    flex: 1;
    min-width: 0;
  }

  .record-dialog .el-form-item__content>div .el-input,
  .record-dialog .el-form-item__content>div .el-select {
    flex: 1;
    min-width: 0;
  }
</style>