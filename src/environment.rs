//! 环境变量管理：数据模型 + 面向 UI 的服务调用封装。
//!
//! 环境变量实际保存在注册表里（系统变量在 HKLM），修改需要高权限，
//! 因此所有读写都交给已有的高权限服务 `ToolboxService` 完成，
//! 这里只负责整理请求、解析结果与把错误翻译成用户可读的提示。

use serde::Deserialize;

use crate::service_client::{self, ServiceError};

/// 环境变量作用域。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EnvScope {
    /// 当前用户（HKEY_USERS\<SID>\Environment）。
    #[default]
    User,
    /// 整台机器（HKLM\SYSTEM\...\Environment）。
    System,
}

impl EnvScope {
    /// 作用域顺序（与界面上的切换按钮一致）。
    pub(crate) const ALL: [Self; 2] = [Self::User, Self::System];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::User => "用户变量",
            Self::System => "系统变量",
        }
    }

    /// 传给服务的取值。
    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
        }
    }
}

/// 一个环境变量。
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct EnvVar {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) value: String,
    /// 是否为 REG_EXPAND_SZ（值里含 %VAR% 引用）。
    #[serde(default)]
    pub(crate) expand: bool,
}

impl EnvVar {
    /// 界面上展示的值摘要：换行替换为空格，过长由调用方截断。
    pub(crate) fn preview(&self) -> String {
        self.value.replace(['\r', '\n'], " ")
    }
}

/// 一次读取得到的用户 / 系统变量。
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct EnvSnapshot {
    #[serde(default)]
    pub(crate) user: Vec<EnvVar>,
    #[serde(default)]
    pub(crate) system: Vec<EnvVar>,
}

impl EnvSnapshot {
    pub(crate) fn vars(&self, scope: EnvScope) -> &[EnvVar] {
        match scope {
            EnvScope::User => &self.user,
            EnvScope::System => &self.system,
        }
    }

    pub(crate) fn vars_mut(&mut self, scope: EnvScope) -> &mut Vec<EnvVar> {
        match scope {
            EnvScope::User => &mut self.user,
            EnvScope::System => &mut self.system,
        }
    }

    /// 按名称（忽略大小写）查找。
    pub(crate) fn find(&self, scope: EnvScope, name: &str) -> Option<&EnvVar> {
        self.vars(scope)
            .iter()
            .find(|var| var.name.eq_ignore_ascii_case(name))
    }

    /// 写入或更新一个变量，并保持列表按名称排序。
    pub(crate) fn upsert(&mut self, scope: EnvScope, var: EnvVar) {
        let vars = self.vars_mut(scope);
        vars.retain(|existing| !existing.name.eq_ignore_ascii_case(&var.name));
        vars.push(var);
        vars.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        });
    }

    /// 删除一个变量。
    pub(crate) fn remove(&mut self, scope: EnvScope, name: &str) {
        self.vars_mut(scope)
            .retain(|var| !var.name.eq_ignore_ascii_case(name));
    }
}

/// 多值变量的分隔符（PATH / PSModulePath 等）。
const VALUE_SEPARATOR: char = ';';

/// 是否按「多条目」方式编辑：Path（即使当前为空）或值里已经含分号。
pub(crate) fn is_multi_value(name: &str, value: &str) -> bool {
    name.eq_ignore_ascii_case("path") || value.contains(VALUE_SEPARATOR)
}

/// 把多值变量拆成条目：保持顺序，去掉首尾空白与空条目。
pub(crate) fn split_value(value: &str) -> Vec<String> {
    value
        .split(VALUE_SEPARATOR)
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// 把条目合并回变量值：按顺序用 `;` 连接，跳过空条目。
pub(crate) fn join_value(parts: &[String]) -> String {
    let separator = VALUE_SEPARATOR.to_string();
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(&separator)
}

/// 变量名校验（与服务端一致，先在这里拦掉明显错误）。
pub(crate) fn validate_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("请输入变量名".into());
    }
    if name.contains('=') {
        return Err("变量名不能包含 =".into());
    }
    Ok(())
}

fn validate_value(value: &str) -> Result<(), String> {
    if value.contains('\0') {
        return Err("变量值不能包含空字符".into());
    }
    Ok(())
}

/// 读取全部环境变量。
pub(crate) fn list() -> Result<EnvSnapshot, String> {
    service_client::list_env_vars().map_err(service_error)
}

/// 保存变量。`old_name` 为本次编辑的原始名称：改名时会先写入新名再删除旧名。
pub(crate) fn save(
    scope: EnvScope,
    old_name: Option<&str>,
    new_name: &str,
    value: &str,
) -> Result<String, String> {
    validate_name(new_name)?;
    validate_value(value)?;
    let new_name = new_name.trim();

    if let Some(old_name) = old_name.map(str::trim).filter(|name| !name.is_empty()) {
        if !old_name.eq_ignore_ascii_case(new_name) {
            if old_name.eq_ignore_ascii_case("path") {
                return Err("Path 是关键变量，不允许改名（可直接修改值）".into());
            }
            service_client::set_env_var(scope, new_name, value).map_err(service_error)?;
            return match service_client::delete_env_var(scope, old_name) {
                Ok(_) => {
                    broadcast_change();
                    Ok(format!("已保存并重命名为「{new_name}」"))
                }
                Err(error) => Err(format!(
                    "新变量已写入，但删除旧变量「{old_name}」失败：{}",
                    service_error(error)
                )),
            };
        }
    }

    let message = service_client::set_env_var(scope, new_name, value).map_err(service_error)?;
    broadcast_change();
    Ok(message)
}

/// 删除变量。
pub(crate) fn delete(scope: EnvScope, name: &str) -> Result<String, String> {
    let message = service_client::delete_env_var(scope, name).map_err(service_error)?;
    broadcast_change();
    Ok(message)
}

/// 通知当前会话的窗口环境变量已变化（资源管理器会刷新自己的环境块）。
///
/// 服务运行在会话 0，`HWND_BROADCAST` 只在服务自己的会话里广播，
/// 到不了用户会话的资源管理器，所以这一步必须由 UI 进程来做。
fn broadcast_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };

    let payload: Vec<u16> = "Environment".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(payload.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_value_keeps_order_and_drops_empty_parts() {
        assert_eq!(
            split_value(r"C:\A;; C:\B ;"),
            vec![r"C:\A".to_string(), r"C:\B".to_string()]
        );
    }

    #[test]
    fn join_value_trims_and_skips_empty_parts() {
        let parts = vec![
            r" C:\A ".to_string(),
            "   ".to_string(),
            r"C:\B".to_string(),
        ];
        assert_eq!(join_value(&parts), r"C:\A;C:\B");
    }

    #[test]
    fn multi_value_detection_covers_path_and_semicolons() {
        assert!(is_multi_value("Path", ""));
        assert!(is_multi_value("PSModulePath", r"C:\A;C:\B"));
        assert!(!is_multi_value("JAVA_HOME", r"C:\Java"));
    }
}

fn service_error(error: ServiceError) -> String {
    match error {
        ServiceError::Failed(message) if message.contains("未知操作") => format!(
            "服务版本过旧，不支持环境变量管理：请以管理员身份运行 service\\install.bat 更新服务"
        ),
        ServiceError::Failed(message) => message,
        ServiceError::Unavailable => {
            "Toolbox 高权限服务不可用：请以管理员身份运行 service\\install.bat 安装并启动服务后再管理环境变量"
                .into()
        }
    }
}
