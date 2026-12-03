import { createRouter, createWebHistory } from 'vue-router'
import Login from '../components/Login.vue';
import { useAuthStore } from '../store/auth';
import { ElMessageBox } from 'element-plus';

// 除首屏登录页外一律按需加载，避免所有页面及其重型依赖（表格、编辑器、xlsx）打进首屏包
const Register = () => import('../components/Register.vue');
const RecoverPassword = () => import('../components/RecoverPassword.vue');
const Manager = () => import('../components/Manager.vue');
const PasswordManage = () => import('../views/passwordManage.vue');
const Tools = () => import('../views/tools.vue');
const LedgerManage = () => import('../views/ledgerManage.vue');
const ConfigCenter = () => import('../views/settings.vue');


const routes = [
  {
    path: '/',
    name: 'Login',
    component: Login,
  },
  {
    path: '/register',
    name: 'Register',
    component: Register,
  },
  {
    path: '/recover',
    name: 'RecoverPassword',
    component: RecoverPassword,
  },
  {
    path: '/manager',
    name: 'Manager',
    component: Manager,
    children: [
      {
        path: '/passwordManage',
        name: 'PasswordManage',
        meta: {
          requiresAuth: true,
          permissions: ["user.isLogin"]
        },
        component: PasswordManage,
      },
      {
        path: '/account',
        redirect: { path: '/settings', query: { tab: 'account' } },
      },
      {
        path: '/settings',
        name: 'Settings',
        meta: {
          requiresAuth: true,
          permissions: ['user.isLogin']
        },
        component: ConfigCenter,
      },
      {
        path: '/ledgerManage',
        name: 'LedgerManage',
        meta: {
          requiresAuth: true,
          permissions: ['user.isLogin']
        },
        component: LedgerManage,
      },
      {
        path: '/set',
        redirect: { path: '/settings', query: { tab: 'system' } },
      },
      {
        path: '/tools',
        name: 'Tools',
        component: Tools,
      },
      {
        // 旧地址（/dashboard、/about、/introduce 等已下线）统一回到密码管理
        path: '/:pathMatch(.*)*',
        redirect: '/passwordManage'
      }
    ]
  }

];

const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes,
});

router.beforeEach(async (to) => {
  const authStore = useAuthStore()
  // 需要认证页面
  if (to.meta.requiresAuth) {
    // 检查会话状态
    await authStore.checkSession();
    if (!authStore.username) {
      // 未登录，重定向到登录页
      return '/'
    } else {
      const requiredPermissions = to.meta.permissions;
      // 已登录，不需要权限验证的路由直接放行
      if (requiredPermissions === undefined) {
        return true;
      }
      if (!Array.isArray(requiredPermissions)) {
        ElMessageBox.alert("权限配置错误", "提示", { type: 'error' });
        return '/tools'; // 跳转到错误页面
      }
      // 检查权限
      const hasPermission = requiredPermissions.every(perm =>
        authStore.hasPermission(perm)
      )
      if (!hasPermission) {
        return '/tools'
      }
      return true
    }
  }
  return true

})

export default router;
