<template>
  <div class="config-center">
    <el-tabs v-model="activeTab" class="config-tabs">
      <el-tab-pane label="账户与安全" name="account" lazy>
        <AccountPanel />
      </el-tab-pane>
      <el-tab-pane label="系统与密钥" name="system" lazy>
        <SystemPanel />
      </el-tab-pane>
    </el-tabs>
  </div>
</template>

<script setup>
  import { ref, watch, onMounted } from 'vue';
  import { useRoute, useRouter } from 'vue-router';
  import AccountPanel from './account.vue';
  import SystemPanel from './set.vue';

  const route = useRoute();
  const router = useRouter();
  const TAB_STORAGE_KEY = 'configCenterTab';
  const TABS = ['account', 'system'];

  const pickTab = (value) => (TABS.includes(value) ? value : '');

  const activeTab = ref(
    pickTab(route.query.tab) ||
    pickTab(sessionStorage.getItem(TAB_STORAGE_KEY)) ||
    'account'
  );

  // 标签页同步到地址栏，刷新/分享后仍停留在同一分区
  watch(activeTab, (tab) => {
    sessionStorage.setItem(TAB_STORAGE_KEY, tab);
    if (route.query.tab !== tab) {
      router.replace({ path: route.path, query: { ...route.query, tab } });
    }
  });

  // 支持 /account、/set 等旧地址带 ?tab= 跳转过来
  onMounted(() => {
    const tabFromQuery = pickTab(route.query.tab);
    if (tabFromQuery) {
      activeTab.value = tabFromQuery;
    }
  });
</script>

<style scoped>
  .config-center {
    box-sizing: border-box;
    width: 100%;
    max-width: 1440px;
    height: 100%;
    margin: 0 auto;
    padding: 0 16px 16px;
    overflow-y: auto;
  }

  .config-tabs :deep(.el-tabs__header) {
    position: sticky;
    top: 0;
    z-index: 5;
    margin: 0 0 12px;
    padding-top: 6px;
    background: var(--bg-container);
  }

  .config-tabs :deep(.el-tabs__nav-wrap::after) {
    height: 1px;
    background: var(--border-color);
  }

  .config-tabs :deep(.el-tabs__item) {
    height: 36px;
    line-height: 36px;
    padding: 0 18px;
    font-size: 14px;
    font-weight: 500;
  }

  .config-tabs :deep(.el-tabs__active-bar) {
    height: 2px;
  }

  @media (max-width: 768px) {
    .config-center {
      padding: 0 10px 10px;
    }

    .config-tabs :deep(.el-tabs__item) {
      padding: 0 12px;
    }
  }
</style>
