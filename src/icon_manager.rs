//! 图标管理器：进程内图标缓存、任务去重与专用后台 Worker。

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, UNIX_EPOCH};

use gpui::{AppContext, AsyncApp, Context, RenderImage, Timer, WeakEntity};

use crate::icon_worker::IconWorkers;

/// 图标缓存条目上限。单张 96×96 BGRA 约 36 KB，512 张约 18 MB；
/// 超出后按最久未使用淘汰像素数据，避免长期运行后缓存无限增长。
const MAX_CACHED_ICONS: usize = 512;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct IconKey {
    kind: String,
    identity: String,
    size: u32,
}

pub(crate) struct IconManager {
    cache: HashMap<IconKey, Arc<RenderImage>>,
    /// 缓存的最久未使用顺序，队首最旧。
    cache_lru: VecDeque<IconKey>,
    resource_map: HashMap<i64, IconKey>,
    pending: HashSet<IconKey>,
    pending_versions: HashMap<IconKey, u64>,
    failed: HashSet<IconKey>,
    epoch: u64,
    resource_versions: HashMap<i64, u64>,
    path_keys: HashMap<String, HashSet<IconKey>>,
    key_paths: HashMap<IconKey, HashSet<String>>,
    path_stamps: HashMap<String, (u64, u64)>,
    workers: IconWorkers,
    app_view: WeakEntity<crate::app::ToolboxApp>,
}

impl IconManager {
    pub(crate) fn new(
        app_view: WeakEntity<crate::app::ToolboxApp>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(|this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let cx = cx.clone();
            async move {
                let mut ticks = 0u32;
                loop {
                    // 每 3 秒检查一次 shell 事件；没有事件时每 10 次（30 秒）
                    // 才扫一遍已缓存路径的时间戳，减少后台唤醒。
                    Timer::after(Duration::from_secs(3)).await;
                    ticks = ticks.wrapping_add(1);
                    let assoc_changed = crate::shell_watcher::take_assoc_changed();
                    let file_changed = crate::shell_watcher::take_file_changed();
                    if !assoc_changed && !file_changed && ticks % 10 != 0 {
                        continue;
                    }
                    let _ = cx.update(|cx| {
                        if let Some(manager) = this.upgrade() {
                            manager.update(cx, |manager, cx| {
                                if assoc_changed {
                                    manager.on_assoc_changed(cx);
                                } else if file_changed || ticks % 10 == 0 {
                                    manager.refresh_file_stamps(cx);
                                }
                            });
                        }
                    });
                }
            }
        })
        .detach();
        crate::shell_watcher::start();

        Self {
            cache: HashMap::new(),
            cache_lru: VecDeque::new(),
            resource_map: HashMap::new(),
            pending: HashSet::new(),
            pending_versions: HashMap::new(),
            failed: HashSet::new(),
            epoch: 0,
            resource_versions: HashMap::new(),
            path_keys: HashMap::new(),
            key_paths: HashMap::new(),
            path_stamps: HashMap::new(),
            workers: IconWorkers::new(2),
            app_view,
        }
    }

    /// 获取图标；未命中时提交后台提取任务并返回 None。
    pub(crate) fn get_or_request(
        &mut self,
        resource_id: i64,
        rtype: &str,
        path: Option<&str>,
        high_priority: bool,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let Some(raw_path) = path else {
            return None;
        };
        if rtype == "url" {
            return None;
        }

        let key = make_key(rtype, raw_path);
        let cached = self.cache.get(&key).cloned();
        if let Some(image) = cached {
            if self.key_paths_changed(&key) {
                self.drop_key(&key);
            } else {
                self.resource_map.insert(resource_id, key.clone());
                self.touch_lru(&key);
                return Some(image);
            }
        }
        if self.pending.contains(&key) || self.failed.contains(&key) {
            return None;
        }

        let normalized = normalized_path(raw_path);
        self.path_keys
            .entry(normalized.clone())
            .or_default()
            .insert(key.clone());
        self.key_paths
            .entry(key.clone())
            .or_default()
            .insert(normalized.clone());
        if let Some(stamp) = file_stamp(raw_path) {
            self.path_stamps.insert(normalized, stamp);
        }

        crate::logging::debug(
            "icons",
            format!("request icon: resource={resource_id}, path={raw_path}"),
        );
        self.pending.insert(key.clone());
        let version = self.resource_versions.entry(resource_id).or_insert(0);
        *version += 1;
        let version = *version;
        self.pending_versions.insert(key.clone(), version);
        let task_key = key.clone();
        let task_epoch = self.epoch;
        let (result_tx, result_rx) = mpsc::channel();
        crate::logging::trace(
            "icons",
            format!("submit icon task: resource={resource_id}, high_priority={high_priority}"),
        );
        self.workers
            .submit(raw_path.to_string(), high_priority, result_tx);
        let extract_task = cx.background_spawn(async move { result_rx.recv().ok().flatten() });
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let cx = cx.clone();
            async move {
                let result = extract_task.await;
                let _ = cx.update(|cx| {
                    if let Some(manager) = this.upgrade() {
                        manager.update(cx, |manager, cx| {
                            manager.finish(task_key, version, task_epoch, result, cx);
                        });
                    }
                });
            }
        })
        .detach();

        None
    }

    /// 资源变化后使其图标映射失效，下次显示时重新请求。
    pub(crate) fn invalidate(&mut self, resource_id: i64, cx: &mut Context<Self>) {
        let version = self.resource_versions.entry(resource_id).or_insert(0);
        *version += 1;
        if let Some(key) = self.resource_map.get(&resource_id).cloned() {
            self.drop_key(&key);
        }
        self.notify_app(cx);
    }

    /// Windows 文件关联变化：整代缓存作废，但保留 Worker。
    fn on_assoc_changed(&mut self, cx: &mut Context<Self>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.cache.clear();
        self.cache_lru.clear();
        self.resource_map.clear();
        self.pending.clear();
        self.pending_versions.clear();
        self.failed.clear();
        self.path_keys.clear();
        self.key_paths.clear();
        self.path_stamps.clear();
        crate::logging::info("icons", "association changed; icon cache invalidated");
        self.notify_app(cx);
    }

    /// 检查某个 IconKey 关联的文件是否发生变化。
    fn key_paths_changed(&self, key: &IconKey) -> bool {
        self.key_paths.get(key).into_iter().flatten().any(|path| {
            self.path_stamps
                .get(path)
                .is_some_and(|old| file_stamp(path).is_some_and(|current| current != *old))
        })
    }

    /// 删除一个 IconKey 及其所有索引，同时让引用它的资源版本失效。
    fn drop_key(&mut self, key: &IconKey) {
        self.cache.remove(key);
        if let Some(pos) = self.cache_lru.iter().position(|k| k == key) {
            self.cache_lru.remove(pos);
        }
        self.failed.remove(key);
        self.pending.remove(key);
        self.pending_versions.remove(key);

        if let Some(paths) = self.key_paths.remove(key) {
            for path in paths {
                if let Some(keys) = self.path_keys.get_mut(&path) {
                    keys.remove(key);
                    if keys.is_empty() {
                        self.path_keys.remove(&path);
                    }
                }
            }
        }

        let affected: Vec<i64> = self
            .resource_map
            .iter()
            .filter_map(|(id, mapped)| (*mapped == *key).then_some(*id))
            .collect();
        for id in affected {
            self.resource_map.remove(&id);
            let version = self.resource_versions.entry(id).or_insert(0);
            *version = version.wrapping_add(1);
        }
    }

    /// 扫描已缓存路径的时间戳，发现变化后按路径失效。
    fn refresh_file_stamps(&mut self, cx: &mut Context<Self>) {
        let changed: Vec<String> = self
            .path_stamps
            .iter()
            .filter_map(|(path, old)| {
                file_stamp(path).and_then(|current| (current != *old).then(|| path.clone()))
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        self.invalidate_paths(&changed);
        crate::logging::info(
            "icons",
            format!("file icon source changed: {} path(s)", changed.len()),
        );
        self.notify_app(cx);
    }

    /// 按路径清理图标缓存。
    fn invalidate_paths(&mut self, paths: &[String]) {
        let keys: HashSet<IconKey> = paths
            .iter()
            .flat_map(|path| {
                self.path_keys
                    .get(path)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
            })
            .collect();
        for key in keys {
            self.drop_key(&key);
        }
        for path in paths {
            self.path_stamps.remove(path);
            self.path_keys.remove(path);
        }
    }

    fn finish(
        &mut self,
        key: IconKey,
        version: u64,
        task_epoch: u64,
        result: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        if task_epoch != self.epoch
            || self.pending_versions.get(&key).copied() != Some(version)
        {
            // 过期结果：丢弃并触发一次重绘，让最新版本号的任务能被提交。
            self.notify_app(cx);
            return;
        }

        self.pending.remove(&key);
        self.pending_versions.remove(&key);
        match result {
            Some(image) => {
                self.cache.insert(key.clone(), image);
                self.touch_lru(&key);
                self.trim_cache();
            }
            None => {
                self.failed.insert(key);
            }
        }
        self.notify_app(cx);
    }

    /// 把 key 移到 LRU 队尾（最近使用）。
    fn touch_lru(&mut self, key: &IconKey) {
        if let Some(pos) = self.cache_lru.iter().position(|k| k == key) {
            self.cache_lru.remove(pos);
        }
        self.cache_lru.push_back(key.clone());
    }

    /// 淘汰最久未用的图标像素。
    /// 只清 cache，不动 resource_map / 版本号：活跃资源仍可按需重新提取，
    /// 不会因为失效连锁触发大面积重绘。
    fn trim_cache(&mut self) {
        while self.cache_lru.len() > MAX_CACHED_ICONS {
            match self.cache_lru.pop_front() {
                Some(key) => {
                    self.cache.remove(&key);
                }
                None => break,
            }
        }
    }

    fn notify_app(&self, cx: &mut Context<Self>) {
        cx.notify();
        // 不要在 ToolboxApp 的 update/render/事件回调里直接再次 update 它，
        // 否则 GPUI 会触发 “already being updated” panic。投递到下一个异步帧再通知。
        let app = self.app_view.clone();
        cx.spawn(|_: WeakEntity<Self>, cx: &mut AsyncApp| {
            let cx = cx.clone();
            async move {
                let _ = cx.update(|cx| {
                    if let Some(app) = app.upgrade() {
                        app.update(cx, |_, cx| cx.notify());
                    }
                });
            }
        })
        .detach();
    }
}

fn normalized_path(path: &str) -> String {
    PathBuf::from(path)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(path))
        .to_string_lossy()
        .into_owned()
}

fn file_stamp(path: &str) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    Some((modified, meta.len()))
}

fn make_key(rtype: &str, path: &str) -> IconKey {
    let normalized = normalized_path(path);
    let identity = crate::icon_resolver::resolve_icon_identity(rtype, path)
        .unwrap_or(normalized);
    IconKey {
        kind: rtype.to_ascii_lowercase(),
        identity,
        size: 48,
    }
}
