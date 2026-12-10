//! resource / resource_entry 表的数据访问层。
//!
//! 资源实体与入口关联分离：
//! - `resource`       存储真实资源信息（folder / file / app / url）
//! - `resource_entry`  建立资源与目录（catalog_node）的绑定关系

use std::collections::HashSet;

use super::sqlite_sys::{self, Connection, Param};

/// 资源类型，对应 resource.type 的允许值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceType {
    /// 本地文件夹。
    Folder,
    /// 本地普通文件。
    File,
    /// 应用程序 / 可执行文件。
    App,
    /// 快捷方式（.lnk）。
    Shortcut,
    /// 网址。
    Url,
}

impl ResourceType {
    // @Description: 返回资源类型对应的数据库字符串
    // @return 类型字符串（folder / file / app / shortcut / url）
    pub fn as_str(self) -> &'static str {
        match self {
            ResourceType::Folder => "folder",
            ResourceType::File => "file",
            ResourceType::App => "app",
            ResourceType::Shortcut => "shortcut",
            ResourceType::Url => "url",
        }
    }

    // @Description: 由数据库字符串解析资源类型
    // @param s 数据库 type 列的值
    // @return 对应类型（无法识别时为 None）
    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "folder" => Some(ResourceType::Folder),
            "file" => Some(ResourceType::File),
            "app" => Some(ResourceType::App),
            "shortcut" => Some(ResourceType::Shortcut),
            "url" => Some(ResourceType::Url),
            _ => None,
        }
    }
}

/// 资源实体。
/// 字段与 resource 表保持一致，部分字段暂未参与 UI 展示。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Resource {
    pub id: i64,
    pub rtype: String,
    pub identity_key: String,
    pub name: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub target_path: Option<String>,
    pub launch_args: Option<String>,
    pub working_dir: Option<String>,
    pub icon_cache_key: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_opened_at: Option<i64>,
    pub open_count: i64,
}

/// 资源入口（资源在某个目录中的绑定）。
/// 字段与 resource_entry 表保持一致，部分字段暂未参与 UI 展示。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ResourceEntry {
    pub id: i64,
    pub catalog_id: i64,
    pub resource_id: i64,
    pub display_name: Option<String>,
    pub icon_override: Option<String>,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// @Description: 把一行查询结果映射为 Resource
// @param row 单行参数数组（14 列）
// @return 解析出的资源（列数不足时返回 None）
fn row_to_resource(row: &[Param]) -> Option<Resource> {
    if row.len() < 14 {
        return None;
    }
    Some(Resource {
        id: sqlite_sys::as_i64(&row[0]).unwrap_or(0),
        rtype: sqlite_sys::as_string(&row[1]).unwrap_or_default(),
        identity_key: sqlite_sys::as_string(&row[2]).unwrap_or_default(),
        name: sqlite_sys::as_string(&row[3]).unwrap_or_default(),
        path: sqlite_sys::as_opt_string(&row[4]),
        url: sqlite_sys::as_opt_string(&row[5]),
        target_path: sqlite_sys::as_opt_string(&row[6]),
        launch_args: sqlite_sys::as_opt_string(&row[7]),
        working_dir: sqlite_sys::as_opt_string(&row[8]),
        icon_cache_key: sqlite_sys::as_opt_string(&row[9]),
        created_at: sqlite_sys::as_i64(&row[10]).unwrap_or(0),
        updated_at: sqlite_sys::as_i64(&row[11]).unwrap_or(0),
        last_opened_at: match &row[12] {
            Param::Null => None,
            v => sqlite_sys::as_i64(v),
        },
        open_count: sqlite_sys::as_i64(&row[13]).unwrap_or(0),
    })
}

// @Description: 按 identity_key 查询资源实体
// @param conn 数据库连接
// @param identity_key 资源唯一标识
// @return 命中的资源（不存在时为 None）
pub fn get_resource_by_identity_key(
    conn: &Connection,
    identity_key: &str,
) -> Result<Option<Resource>, String> {
    let rows = conn.query(
        "SELECT id, type, identity_key, name, path, url, target_path, launch_args, working_dir,
                icon_cache_key, created_at, updated_at, last_opened_at, open_count
         FROM resource WHERE identity_key = ?1",
        &[Param::from(identity_key)],
    )?;
    Ok(rows.first().and_then(|r| row_to_resource(r)))
}

// @Description: 按资源 id 查询资源实体
// @param conn 数据库连接
// @param resource_id 资源 id
// @return 命中的资源（不存在时为 None）
pub fn get_resource_by_id(
    conn: &Connection,
    resource_id: i64,
) -> Result<Option<Resource>, String> {
    let rows = conn.query(
        "SELECT id, type, identity_key, name, path, url, target_path, launch_args, working_dir,
                icon_cache_key, created_at, updated_at, last_opened_at, open_count
         FROM resource WHERE id = ?1",
        &[Param::Int64(resource_id)],
    )?;
    Ok(rows.first().and_then(|r| row_to_resource(r)))
}

// @Description: 插入资源实体
// @param conn 数据库连接
// @param rtype 资源类型
// @param identity_key 资源唯一标识
// @param name 资源名称
// @param path 本地路径（folder / file / app 使用）
// @param url 网址（url 使用）
// @param target_path 快捷方式目标路径（app 使用）
// @return 新资源 id
pub fn insert_resource(
    conn: &Connection,
    rtype: ResourceType,
    identity_key: &str,
    name: &str,
    path: Option<&str>,
    url: Option<&str>,
    target_path: Option<&str>,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "INSERT INTO resource (type, identity_key, name, path, url, target_path,
                               created_at, updated_at, open_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
        &[
            Param::from(rtype.as_str()),
            Param::from(identity_key),
            Param::from(name),
            Param::from(path),
            Param::from(url),
            Param::from(target_path),
            Param::Int64(now),
            Param::Int64(now),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

// @Description: 插入资源实体；若 identity_key 已存在则直接返回已有 id
// @param conn 数据库连接
// @param rtype 资源类型
// @param identity_key 资源唯一标识
// @param name 资源名称
// @param path 本地路径
// @param url 网址
// @param target_path 快捷方式目标路径
// @return 资源 id（新建或已有）
pub fn insert_or_get_resource(
    conn: &Connection,
    rtype: ResourceType,
    identity_key: &str,
    name: &str,
    path: Option<&str>,
    url: Option<&str>,
    target_path: Option<&str>,
) -> Result<i64, String> {
    if let Some(existing) = get_resource_by_identity_key(conn, identity_key)? {
        return Ok(existing.id);
    }
    insert_resource(conn, rtype, identity_key, name, path, url, target_path)
}

// @Description: 插入资源入口（绑定资源到目录）
//               使用 INSERT OR IGNORE 避免同一目录重复绑定同一资源
// @param conn 数据库连接
// @param catalog_id 目录 id
// @param resource_id 资源 id
// @param display_name 自定义显示名称（None 表示使用资源名称）
// @param sort_order 同级排序
// @return 影响行数（0 表示该绑定已存在）
pub fn insert_entry(
    conn: &Connection,
    catalog_id: i64,
    resource_id: i64,
    display_name: Option<&str>,
    sort_order: i64,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "INSERT OR IGNORE INTO resource_entry
         (catalog_id, resource_id, display_name, sort_order, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[
            Param::Int64(catalog_id),
            Param::Int64(resource_id),
            Param::from(display_name),
            Param::Int64(sort_order),
            Param::Int64(now),
            Param::Int64(now),
        ],
    )
}

// @Description: 查询某目录下一个可用的入口排序值
// @param conn 数据库连接
// @param catalog_id 目录 id
// @return 下一个排序值
pub fn next_entry_sort_order(conn: &Connection, catalog_id: i64) -> Result<i64, String> {
    let rows = conn.query(
        "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM resource_entry WHERE catalog_id = ?1",
        &[Param::Int64(catalog_id)],
    )?;
    Ok(rows.first().and_then(|r| sqlite_sys::as_i64(&r[0])).unwrap_or(0))
}

// @Description: 按给定顺序重排同一分组下的资源入口
//               先校验顺序覆盖全部入口且无重复，再在事务中逐条写 sort_order。
// @param conn 数据库连接
// @param catalog_id 分组 id
// @param ordered_entry_ids 期望的新顺序（资源入口 id 列表）
// @return 是否发生排序变化
pub fn reorder_entries(
    conn: &Connection,
    catalog_id: i64,
    ordered_entry_ids: &[i64],
) -> Result<bool, String> {
    with_transaction(conn, || {
        let rows = conn.query(
            "SELECT id FROM resource_entry WHERE catalog_id = ?1",
            &[Param::Int64(catalog_id)],
        )?;
        let existing: HashSet<i64> = rows
            .iter()
            .filter_map(|row| sqlite_sys::as_i64(&row[0]))
            .collect();
        let requested: HashSet<i64> = ordered_entry_ids.iter().copied().collect();

        if ordered_entry_ids.len() != requested.len()
            || existing != requested
        {
            return Err("资源顺序已变化，请重试".into());
        }

        let current: Vec<i64> = conn.query(
            "SELECT id FROM resource_entry WHERE catalog_id = ?1 ORDER BY sort_order, id",
            &[Param::Int64(catalog_id)],
        )?
        .iter()
        .filter_map(|row| sqlite_sys::as_i64(&row[0]))
        .collect();
        if current.as_slice() == ordered_entry_ids {
            return Ok(false);
        }

        let now = now_ms();
        for (index, entry_id) in ordered_entry_ids.iter().enumerate() {
            conn.execute(
                "UPDATE resource_entry SET sort_order = ?1, updated_at = ?2
                 WHERE id = ?3 AND catalog_id = ?4",
                &[
                    Param::Int64(index as i64),
                    Param::Int64(now),
                    Param::Int64(*entry_id),
                    Param::Int64(catalog_id),
                ],
            )?;
        }
        Ok(true)
    })
}

// @Description: 把一行 JOIN 查询结果映射为 (入口, 资源)
// @param row 单行参数数组（21 列）
// @return 解析结果（列数不足时返回 None）
fn map_entry_resource(row: &[Param]) -> Option<(ResourceEntry, Resource)> {
    if row.len() < 21 {
        return None;
    }
    let entry = ResourceEntry {
        id: sqlite_sys::as_i64(&row[0]).unwrap_or(0),
        catalog_id: sqlite_sys::as_i64(&row[1]).unwrap_or(0),
        resource_id: sqlite_sys::as_i64(&row[2]).unwrap_or(0),
        display_name: sqlite_sys::as_opt_string(&row[3]),
        icon_override: sqlite_sys::as_opt_string(&row[4]),
        sort_order: sqlite_sys::as_i64(&row[5]).unwrap_or(0),
        created_at: sqlite_sys::as_i64(&row[6]).unwrap_or(0),
        updated_at: sqlite_sys::as_i64(&row[7]).unwrap_or(0),
    };
    let resource = Resource {
        id: entry.resource_id,
        rtype: sqlite_sys::as_string(&row[8]).unwrap_or_default(),
        identity_key: sqlite_sys::as_string(&row[9]).unwrap_or_default(),
        name: sqlite_sys::as_string(&row[10]).unwrap_or_default(),
        path: sqlite_sys::as_opt_string(&row[11]),
        url: sqlite_sys::as_opt_string(&row[12]),
        target_path: sqlite_sys::as_opt_string(&row[13]),
        launch_args: sqlite_sys::as_opt_string(&row[14]),
        working_dir: sqlite_sys::as_opt_string(&row[15]),
        icon_cache_key: sqlite_sys::as_opt_string(&row[16]),
        created_at: sqlite_sys::as_i64(&row[17]).unwrap_or(0),
        updated_at: sqlite_sys::as_i64(&row[18]).unwrap_or(0),
        last_opened_at: match &row[19] {
            Param::Null => None,
            v => sqlite_sys::as_i64(v),
        },
        open_count: sqlite_sys::as_i64(&row[20]).unwrap_or(0),
    };
    Some((entry, resource))
}

// @Description: 查询指定分组（目录）下的全部资源入口及关联资源
// @param conn 数据库连接
// @param catalog_id 分组 id
// @return (入口, 资源) 列表，按排序排列
pub fn list_entries_for_catalog(
    conn: &Connection,
    catalog_id: i64,
) -> Result<Vec<(ResourceEntry, Resource)>, String> {
    let rows = conn.query(
        "SELECT e.id, e.catalog_id, e.resource_id, e.display_name, e.icon_override, e.sort_order,
                e.created_at, e.updated_at,
                r.type, r.identity_key, r.name, r.path, r.url, r.target_path, r.launch_args,
                r.working_dir, r.icon_cache_key, r.created_at, r.updated_at,
                r.last_opened_at, r.open_count
         FROM resource_entry e
         JOIN resource r ON e.resource_id = r.id
         WHERE e.catalog_id = ?1
         ORDER BY e.sort_order",
        &[Param::Int64(catalog_id)],
    )?;
    Ok(rows.iter().filter_map(|r| map_entry_resource(r)).collect())
}

// @Description: 删除资源入口（不删除资源实体）
// @param conn 数据库连接
// @param entry_id 入口 id
// @return 影响行数
pub fn delete_entry(conn: &Connection, entry_id: i64) -> Result<i64, String> {
    conn.execute(
        "DELETE FROM resource_entry WHERE id = ?1",
        &[Param::Int64(entry_id)],
    )
}

// @Description: 更新资源入口的显示名称
// @param conn 数据库连接
// @param entry_id 入口 id
// @param name 新显示名称
// @return 影响行数
pub fn update_entry_display_name(
    conn: &Connection,
    entry_id: i64,
    name: &str,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE resource_entry SET display_name = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::from(name),
            Param::Int64(now),
            Param::Int64(entry_id),
        ],
    )
}

// @Description: 把资源入口移动到另一个目录（拖动资源卡片到目录节点）。
//               目标目录已有同一资源时删除源入口，避免唯一约束冲突；
//               源与目标相同时不做改动。
// @param conn 数据库连接
// @param entry_id 资源入口 id
// @param target_catalog_id 目标目录 id
// @return 是否实际发生移动
pub fn move_entry(
    conn: &Connection,
    entry_id: i64,
    target_catalog_id: i64,
) -> Result<bool, String> {
    with_transaction(conn, || {
        let rows = conn.query(
            "SELECT catalog_id, resource_id FROM resource_entry WHERE id = ?1",
            &[Param::Int64(entry_id)],
        )?;
        let Some(row) = rows.first() else {
            return Ok(false);
        };
        let source_catalog_id = sqlite_sys::as_i64(&row[0]).unwrap_or(0);
        let resource_id = sqlite_sys::as_i64(&row[1]).unwrap_or(0);
        if source_catalog_id == target_catalog_id {
            return Ok(false);
        }

        let sort_order = next_entry_sort_order(conn, target_catalog_id)?;
        let duplicated = !conn
            .query(
                "SELECT id FROM resource_entry WHERE catalog_id = ?1 AND resource_id = ?2 LIMIT 1",
                &[Param::Int64(target_catalog_id), Param::Int64(resource_id)],
            )?
            .is_empty();

        if duplicated {
            conn.execute(
                "DELETE FROM resource_entry WHERE id = ?1",
                &[Param::Int64(entry_id)],
            )?;
        } else {
            let now = now_ms();
            conn.execute(
                "UPDATE resource_entry SET catalog_id = ?1, sort_order = ?2, updated_at = ?3
                 WHERE id = ?4",
                &[
                    Param::Int64(target_catalog_id),
                    Param::Int64(sort_order),
                    Param::Int64(now),
                    Param::Int64(entry_id),
                ],
            )?;
        }
        Ok(true)
    })
}

// 注意：编辑资源时禁止改变资源类型，因此不再提供可修改 type 的
// `update_resource`。资源编辑统一走 `update_resource_details`（不含 type）。

// @Description: 在一个事务中执行操作；成功提交，失败回滚
// @param conn 数据库连接
// @param f 事务内操作，返回业务结果或错误
// @return 业务结果或错误（回滚后透传错误）
pub fn with_transaction<T>(
    conn: &Connection,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    conn.exec_batch("BEGIN IMMEDIATE")?;
    match f() {
        Ok(value) => {
            conn.exec_batch("COMMIT")?;
            Ok(value)
        }
        Err(e) => {
            // 回滚失败不覆盖原始错误，仅记录
            if let Err(rollback_err) = conn.exec_batch("ROLLBACK") {
                eprintln!("[resource_repo] 事务回滚失败: {rollback_err}");
            }
            Err(e)
        }
    }
}

// @Description: 统计引用指定资源实体的入口数量（用于共享资源提示）
// @param conn 数据库连接
// @param resource_id 资源 id
// @return 入口条数
pub fn count_entries_for_resource(
    conn: &Connection,
    resource_id: i64,
) -> Result<i64, String> {
    let rows = conn.query(
        "SELECT COUNT(*) FROM resource_entry WHERE resource_id = ?1",
        &[Param::Int64(resource_id)],
    )?;
    Ok(rows.first().and_then(|r| sqlite_sys::as_i64(&r[0])).unwrap_or(0))
}

// @Description: 按入口 id 查询资源入口
// @param conn 数据库连接
// @param entry_id 入口 id
// @return 命中的入口（不存在时为 None）
pub fn get_entry_by_id(
    conn: &Connection,
    entry_id: i64,
) -> Result<Option<ResourceEntry>, String> {
    let rows = conn.query(
        "SELECT id, catalog_id, resource_id, display_name, icon_override, sort_order,
                created_at, updated_at
         FROM resource_entry WHERE id = ?1",
        &[Param::Int64(entry_id)],
    )?;
    Ok(rows.first().and_then(|r| {
        if r.len() < 8 {
            return None;
        }
        Some(ResourceEntry {
            id: sqlite_sys::as_i64(&r[0]).unwrap_or(0),
            catalog_id: sqlite_sys::as_i64(&r[1]).unwrap_or(0),
            resource_id: sqlite_sys::as_i64(&r[2]).unwrap_or(0),
            display_name: sqlite_sys::as_opt_string(&r[3]),
            icon_override: sqlite_sys::as_opt_string(&r[4]),
            sort_order: sqlite_sys::as_i64(&r[5]).unwrap_or(0),
            created_at: sqlite_sys::as_i64(&r[6]).unwrap_or(0),
            updated_at: sqlite_sys::as_i64(&r[7]).unwrap_or(0),
        })
    }))
}

// @Description: 更新资源实体的启动参数（仅 app / shortcut 使用）
// @param conn 数据库连接
// @param resource_id 资源 id
// @param launch_args 新启动参数（None 表示清空）
// @return 影响行数
pub fn update_launch_args(
    conn: &Connection,
    resource_id: i64,
    launch_args: Option<&str>,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE resource SET launch_args = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::from(launch_args),
            Param::Int64(now),
            Param::Int64(resource_id),
        ],
    )
}

// @Description: 更新资源实体的目标文件路径（快捷方式 / 应用使用）
// @param conn 数据库连接
// @param resource_id 资源 id
// @param target_path 目标文件路径（None 表示清空）
// @return 影响行数
pub fn update_target_path(
    conn: &Connection,
    resource_id: i64,
    target_path: Option<&str>,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE resource SET target_path = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::from(target_path),
            Param::Int64(now),
            Param::Int64(resource_id),
        ],
    )
}

// @Description: 更新资源实体的核心信息（类型、名称、标识、路径 / 网址、目标路径、启动参数）
// @param conn 数据库连接
// @param resource_id 资源 id
// @param rtype 资源类型（编辑时可修改）
// @param name 资源名称
// @param identity_key 资源唯一标识
// @param path 本地路径
// @param url 网址
// @param target_path 快捷方式目标路径
// @param launch_args 启动参数（可为空）
// @return 影响行数
pub fn update_resource_details(
    conn: &Connection,
    resource_id: i64,
    rtype: ResourceType,
    name: &str,
    identity_key: &str,
    path: Option<&str>,
    url: Option<&str>,
    target_path: Option<&str>,
    launch_args: Option<&str>,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE resource
         SET type = ?1, name = ?2, identity_key = ?3, path = ?4, url = ?5, target_path = ?6,
             launch_args = ?7, updated_at = ?8
         WHERE id = ?9",
        &[
            Param::from(rtype.as_str()),
            Param::from(name),
            Param::from(identity_key),
            Param::from(path),
            Param::from(url),
            Param::from(target_path),
            Param::from(launch_args),
            Param::Int64(now),
            Param::Int64(resource_id),
        ],
    )
}

// @Description: 查询引用指定资源实体的全部入口（快捷方式转换为真实资源时用于合并重复绑定）
// @param conn 数据库连接
// @param resource_id 资源实体 id
// @return 入口列表
pub fn list_entries_for_resource(
    conn: &Connection,
    resource_id: i64,
) -> Result<Vec<ResourceEntry>, String> {
    let rows = conn.query(
        "SELECT id, catalog_id, resource_id, display_name, icon_override, sort_order,
                created_at, updated_at
         FROM resource_entry WHERE resource_id = ?1",
        &[Param::Int64(resource_id)],
    )?;
    Ok(rows.iter().filter_map(|r| row_to_entry(r)).collect())
}

// @Description: 查询指定分组下是否已绑定某资源实体
pub fn find_entry_by_catalog_and_resource(
    conn: &Connection,
    catalog_id: i64,
    resource_id: i64,
) -> Result<Option<ResourceEntry>, String> {
    let rows = conn.query(
        "SELECT id, catalog_id, resource_id, display_name, icon_override, sort_order,
                created_at, updated_at
         FROM resource_entry WHERE catalog_id = ?1 AND resource_id = ?2",
        &[Param::Int64(catalog_id), Param::Int64(resource_id)],
    )?;
    Ok(rows.first().and_then(|r| row_to_entry(r)))
}

fn row_to_entry(row: &[Param]) -> Option<ResourceEntry> {
    if row.len() < 8 {
        return None;
    }
    Some(ResourceEntry {
        id: sqlite_sys::as_i64(&row[0]).unwrap_or(0),
        catalog_id: sqlite_sys::as_i64(&row[1]).unwrap_or(0),
        resource_id: sqlite_sys::as_i64(&row[2]).unwrap_or(0),
        display_name: sqlite_sys::as_opt_string(&row[3]),
        icon_override: sqlite_sys::as_opt_string(&row[4]),
        sort_order: sqlite_sys::as_i64(&row[5]).unwrap_or(0),
        created_at: sqlite_sys::as_i64(&row[6]).unwrap_or(0),
        updated_at: sqlite_sys::as_i64(&row[7]).unwrap_or(0),
    })
}

// @Description: 把资源入口改绑到另一个资源实体（转换后与已存在的真实资源合并）
pub fn repoint_entry(
    conn: &Connection,
    entry_id: i64,
    new_resource_id: i64,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE resource_entry SET resource_id = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::Int64(new_resource_id),
            Param::Int64(now),
            Param::Int64(entry_id),
        ],
    )
}

// @Description: 删除资源实体；仅在确认无入口引用后调用（FK ON DELETE RESTRICT 会兜底保护）
pub fn delete_resource(conn: &Connection, resource_id: i64) -> Result<i64, String> {
    conn.execute(
        "DELETE FROM resource WHERE id = ?1",
        &[Param::Int64(resource_id)],
    )
}

// @Description: 更新资源入口的显示名称；传 None 写入 NULL（回退到资源名称）
// @param conn 数据库连接
// @param entry_id 入口 id
// @param name 新显示名称（None 表示清空自定义名）
// @return 影响行数
pub fn update_entry_display_name_opt(
    conn: &Connection,
    entry_id: i64,
    name: Option<&str>,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE resource_entry SET display_name = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::from(name),
            Param::Int64(now),
            Param::Int64(entry_id),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{catalog_repo, connection, schema};

    #[test]
    fn move_entry_moves_resource_between_catalogs() {
        let dir = std::env::temp_dir().join(format!(
            "pwdm-move-entry-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("workspace.db");
        let conn = connection::open_connection(&path).unwrap();
        schema::ensure_schema(&conn).unwrap();

        let from = catalog_repo::insert_node(&conn, None, "来源", None, 0).unwrap();
        let to = catalog_repo::insert_node(&conn, None, "目标", None, 1).unwrap();
        let resource_id = insert_resource(
            &conn,
            ResourceType::File,
            "file:move.txt",
            "move.txt",
            Some("./move.txt"),
            None,
            None,
        )
        .unwrap();
        insert_entry(&conn, from, resource_id, None, 0).unwrap();
        let entry_id = list_entries_for_catalog(&conn, from).unwrap()[0].0.id;

        assert!(move_entry(&conn, entry_id, to).unwrap());
        assert!(list_entries_for_catalog(&conn, from).unwrap().is_empty());
        assert_eq!(list_entries_for_catalog(&conn, to).unwrap().len(), 1);
        assert!(!move_entry(&conn, entry_id, to).unwrap());

        drop(conn);
        std::fs::remove_dir_all(&dir).ok();
    }
}
