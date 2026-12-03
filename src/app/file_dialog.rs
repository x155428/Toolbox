//! 原生 Windows 文件/文件夹对话框封装。
//!
//! 使用场景：
//! - 便签 Markdown 导入 / 导出；
//! - HTTP 服务器的 Web 包根目录、日志目录、HTTPS 证书 / 私钥选择。

use std::path::PathBuf;

use windows::core::{GUID, IUnknown, PCWSTR, PWSTR};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    Common::COMDLG_FILTERSPEC, FILEOPENDIALOGOPTIONS, FOS_FILEMUSTEXIST, FOS_OVERWRITEPROMPT,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog, IModalWindow,
    SIGDN_FILESYSPATH,
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 选择要导入的 Markdown 文件。
pub(crate) fn pick_markdown_file() -> Option<PathBuf> {
    show_in_sta_thread(DialogSpec::open_markdown())
}

/// 选择 Markdown 导出位置。
pub(crate) fn save_markdown_file(default_name: &str) -> Option<PathBuf> {
    show_in_sta_thread(DialogSpec::save_markdown(default_name))
}

/// 选择文件夹（Web 包根目录、日志目录等）。
pub(crate) fn pick_folder(title: &str) -> Option<PathBuf> {
    show_in_sta_thread(DialogSpec::folder(title))
}

/// 选择文件（证书 / 私钥等）。
pub(crate) fn pick_file(title: &str, filter_name: &str, filter_spec: &str) -> Option<PathBuf> {
    show_in_sta_thread(DialogSpec::file(title, filter_name, filter_spec))
}

/// 选择保存位置（FTP 客户端下载等）。
pub(crate) fn save_file(default_name: &str) -> Option<PathBuf> {
    show_in_sta_thread(DialogSpec::save_file(default_name))
}

/// 对话框参数。
struct DialogSpec {
    save: bool,
    folder: bool,
    title: String,
    default_name: Option<String>,
    filter: Option<(String, String)>,
    default_extension: Option<String>,
}

impl DialogSpec {
    fn open_markdown() -> Self {
        Self {
            save: false,
            folder: false,
            title: "导入 Markdown".to_string(),
            default_name: None,
            filter: Some(("Markdown 文件 (*.md)".to_string(), "*.md".to_string())),
            default_extension: Some("md".to_string()),
        }
    }

    fn save_markdown(default_name: &str) -> Self {
        Self {
            save: true,
            folder: false,
            title: "导出 Markdown".to_string(),
            default_name: Some(default_name.to_string()),
            filter: Some(("Markdown 文件 (*.md)".to_string(), "*.md".to_string())),
            default_extension: Some("md".to_string()),
        }
    }

    fn folder(title: &str) -> Self {
        Self {
            save: false,
            folder: true,
            title: title.to_string(),
            default_name: None,
            filter: None,
            default_extension: None,
        }
    }

    fn file(title: &str, filter_name: &str, filter_spec: &str) -> Self {
        Self {
            save: false,
            folder: false,
            title: title.to_string(),
            default_name: None,
            filter: Some((filter_name.to_string(), filter_spec.to_string())),
            default_extension: None,
        }
    }

    fn save_file(default_name: &str) -> Self {
        Self {
            save: true,
            folder: false,
            title: "保存文件".to_string(),
            default_name: Some(default_name.to_string()),
            filter: None,
            default_extension: None,
        }
    }
}

/// 把对话框放到独立 STA 线程执行。
///
/// 直接在 GPUI 主线程调用时，模态对话框内部会继续泵窗口消息，
/// 可能重入 GPUI 的事件处理并触发 panic；panic 穿过 COM 回调后会
/// 以 `STATUS_STACK_BUFFER_OVERRUN (0xC0000409)` 结束进程。
/// 改为独立线程后，主线程只阻塞等待结果，不再重入。
fn show_in_sta_thread(spec: DialogSpec) -> Option<PathBuf> {
    std::thread::spawn(move || {
        let clsid = if spec.save {
            FileSaveDialog
        } else {
            FileOpenDialog
        };
        show_dialog(&clsid, &spec)
    })
    .join()
    .ok()
    .flatten()
}

fn show_dialog(clsid: &GUID, spec: &DialogSpec) -> Option<PathBuf> {
    // 文件对话框要求 STA；UI 线程若未初始化 COM 则在这里初始化，
    // 已以其他模式初始化时保持现状（此时仍可尝试弹出）。
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = init.is_ok();

    let result = unsafe { run_dialog(clsid, spec) };

    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result
}

unsafe fn run_dialog(clsid: &GUID, spec: &DialogSpec) -> Option<PathBuf> {
    let dialog: IFileDialog = unsafe {
        CoCreateInstance(std::ptr::from_ref(clsid), None::<&IUnknown>, CLSCTX_INPROC_SERVER)
    }
    .ok()?;

    // 路径必须存在；选择文件夹时切换为目录模式，保存时提示覆盖。
    let mut flags = unsafe { dialog.GetOptions() }.ok()?.0;
    flags |= FOS_PATHMUSTEXIST.0;
    if spec.folder {
        flags |= FOS_PICKFOLDERS.0;
    } else if spec.save {
        flags |= FOS_OVERWRITEPROMPT.0;
    } else {
        flags |= FOS_FILEMUSTEXIST.0;
    }
    unsafe { dialog.SetOptions(FILEOPENDIALOGOPTIONS(flags)) }.ok()?;

    if let Some((filter_name, filter_spec)) = &spec.filter {
        let filter_name = wide(filter_name);
        let filter_spec = wide(filter_spec);
        let filters = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(filter_name.as_ptr()),
            pszSpec: PCWSTR(filter_spec.as_ptr()),
        }];
        unsafe { dialog.SetFileTypes(&filters) }.ok()?;
    }

    let title_wide = wide(&spec.title);
    unsafe { dialog.SetTitle(PCWSTR(title_wide.as_ptr())) }.ok()?;

    if let Some(extension) = &spec.default_extension {
        let extension = wide(extension);
        unsafe { dialog.SetDefaultExtension(PCWSTR(extension.as_ptr())) }.ok()?;
    }

    if let Some(default_name) = &spec.default_name {
        let file_name = wide(default_name);
        unsafe { dialog.SetFileName(PCWSTR(file_name.as_ptr())) }.ok()?;
    }

    let modal: &IModalWindow = &dialog;
    unsafe { modal.Show(None) }.ok()?;

    let item = unsafe { dialog.GetResult() }.ok()?;
    let display_name: PWSTR = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
    let path = unsafe { display_name.to_string() }.ok().map(PathBuf::from);
    unsafe { CoTaskMemFree(Some(display_name.0 as *const _)) };
    path
}
