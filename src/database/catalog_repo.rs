//! catalog_node 表的数据访问层。

use super::sqlite_sys::{self, Connection, Param};

/// 分类节点。
/// 字段与 catalog_node 表保持一致，部分字段暂未参与 UI 展示。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct CatalogNode {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub icon: Option<String>,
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

// @Description: 插入分类节点
pub fn insert_node(
    conn: &Connection,
    parent_id: Option<i64>,
    name: &str,
    icon: Option<&str>,
    sort_order: i64,
) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "INSERT INTO catalog_node (parent_id, name, icon, sort_order, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[
            Param::from(parent_id),
            Param::from(name),
            Param::from(icon),
            Param::Int64(sort_order),
            Param::Int64(now),
            Param::Int64(now),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

// @Description: 把一行查询结果映射为 CatalogNode
// @param row 单行参数数组
// @return 解析出的节点（列数不足时返回 None）
fn row_to_node(row: &[Param]) -> Option<CatalogNode> {
    if row.len() < 7 {
        return None;
    }
    Some(CatalogNode {
        id: sqlite_sys::as_i64(&row[0]).unwrap_or(0),
        parent_id: match &row[1] {
            Param::Null => None,
            v => sqlite_sys::as_i64(v),
        },
        name: sqlite_sys::as_string(&row[2]).unwrap_or_default(),
        icon: sqlite_sys::as_opt_string(&row[3]),
        sort_order: sqlite_sys::as_i64(&row[4]).unwrap_or(0),
        created_at: sqlite_sys::as_i64(&row[5]).unwrap_or(0),
        updated_at: sqlite_sys::as_i64(&row[6]).unwrap_or(0),
    })
}

// @Description: 查询所有分类节点（按 parent_id, sort_order 排序）
pub fn list_all_nodes(conn: &Connection) -> Result<Vec<CatalogNode>, String> {
    let rows = conn.query(
        "SELECT id, parent_id, name, icon, sort_order, created_at, updated_at
         FROM catalog_node ORDER BY parent_id, sort_order",
        &[],
    )?;
    Ok(rows.iter().filter_map(|r| row_to_node(r)).collect())
}

// @Description: 查询同级下一个可用的 sort_order
// @param conn 数据库连接
// @param parent_id 父目录 id（None 表示根目录）
// @return 下一个排序值
pub fn next_sort_order(conn: &Connection, parent_id: Option<i64>) -> Result<i64, String> {
    let rows = conn.query(
        "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM catalog_node WHERE parent_id IS ?1",
        &[Param::from(parent_id)],
    )?;
    Ok(rows.first().and_then(|r| sqlite_sys::as_i64(&r[0])).unwrap_or(0))
}

// @Description: 重命名节点并刷新 updated_at
// @param conn 数据库连接
// @param id 节点 id
// @param name 新名称
// @return 是否更新成功（影响行数）
pub fn update_node_name(conn: &Connection, id: i64, name: &str) -> Result<i64, String> {
    let now = now_ms();
    conn.execute(
        "UPDATE catalog_node SET name = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::from(name),
            Param::Int64(now),
            Param::Int64(id),
        ],
    )
}

// @Description: 查询节点父 id
fn node_parent(conn: &Connection, id: i64) -> Result<Option<i64>, String> {
    let rows = conn.query(
        "SELECT parent_id FROM catalog_node WHERE id = ?1",
        &[Param::Int64(id)],
    )?;
    let Some(row) = rows.first() else {
        return Err(format!("节点不存在: {id}"));
    };
    Ok(match &row[0] {
        Param::Null => None,
        value => sqlite_sys::as_i64(value),
    })
}

// @Description: 查询指定父节点下的直接子节点 id（按 sort_order, id）
fn sibling_ids(conn: &Connection, parent_id: Option<i64>) -> Result<Vec<i64>, String> {
    let rows = conn.query(
        "SELECT id FROM catalog_node WHERE parent_id IS ?1 ORDER BY sort_order, id",
        &[Param::from(parent_id)],
    )?;
    Ok(rows
        .iter()
        .filter_map(|row| sqlite_sys::as_i64(&row[0]))
        .collect())
}

// @Description: 判断 new_parent 是否为 node_id 的子孙（防止移动成环）
fn is_descendant(conn: &Connection, new_parent: Option<i64>, node_id: i64) -> Result<bool, String> {
    let Some(parent) = new_parent else {
        return Ok(false);
    };
    if parent == node_id {
        return Ok(true);
    }
    let rows = conn.query(
        "WITH RECURSIVE descendants(id) AS (
             SELECT id FROM catalog_node WHERE parent_id = ?1
             UNION ALL
             SELECT c.id FROM catalog_node c JOIN descendants d ON c.parent_id = d.id
         )
         SELECT COUNT(*) FROM descendants WHERE id = ?2",
        &[Param::Int64(node_id), Param::Int64(parent)],
    )?;
    Ok(rows
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0)
        > 0)
}

// @Description: 移动节点到新父节点下的指定位置，并在事务中重排新旧同级顺序。
// @param conn 数据库连接
// @param node_id 被移动节点 id
// @param new_parent 新父节点 id（None 表示根目录）
// @param new_index 新父节点下的目标下标
pub fn move_node(
    conn: &Connection,
    node_id: i64,
    new_parent: Option<i64>,
    new_index: usize,
) -> Result<(), String> {
    if is_descendant(conn, new_parent, node_id)? {
        return Err("不能把节点移动到自身或其子孙节点下".into());
    }

    let old_parent = node_parent(conn, node_id)?;
    let same_parent = old_parent == new_parent;
    let now = now_ms();

    conn.exec_batch("BEGIN IMMEDIATE;")?;
    let result = (|| -> Result<(), String> {
        let mut order = if same_parent {
            sibling_ids(conn, old_parent)?
        } else {
            sibling_ids(conn, new_parent)?
        };
        order.retain(|id| *id != node_id);
        let index = new_index.min(order.len());
        order.insert(index, node_id);

        for (sort, id) in order.iter().enumerate() {
            conn.execute(
                "UPDATE catalog_node SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                &[
                    Param::from(sort as i64),
                    Param::Int64(now),
                    Param::Int64(*id),
                ],
            )?;
        }

        if !same_parent {
            let mut old_order = sibling_ids(conn, old_parent)?;
            old_order.retain(|id| *id != node_id);
            for (sort, id) in old_order.iter().enumerate() {
                conn.execute(
                    "UPDATE catalog_node SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                    &[
                        Param::from(sort as i64),
                        Param::Int64(now),
                        Param::Int64(*id),
                    ],
                )?;
            }
        }

        conn.execute(
            "UPDATE catalog_node SET parent_id = ?1, sort_order = ?2, updated_at = ?3 WHERE id = ?4",
            &[
                Param::from(new_parent),
                Param::from(index as i64),
                Param::Int64(now),
                Param::Int64(node_id),
            ],
        )?;
        Ok(())
    })();

    match result {
        Ok(()) => conn.exec_batch("COMMIT;"),
        Err(e) => {
            let _ = conn.exec_batch("ROLLBACK;");
            Err(e)
        }
    }
}

// @Description: 删除节点（子节点由外键 ON DELETE CASCADE 级联删除）
// @param conn 数据库连接
// @param id 节点 id
// @return 影响行数
pub fn delete_node(conn: &Connection, id: i64) -> Result<i64, String> {
    conn.execute(
        "DELETE FROM catalog_node WHERE id = ?1",
        &[Param::Int64(id)],
    )
}

// @Description: 清空所有菜单节点（外键 CASCADE 自动清空 resource_entry 绑定）
//               resource 表本身的数据保留（可复用 identity_key）
pub fn clear_all_nodes(conn: &Connection) -> Result<i64, String> {
    let changes = conn.execute("DELETE FROM catalog_node", &[])?;
    Ok(changes)
}
