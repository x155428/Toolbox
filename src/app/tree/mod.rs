#![allow(unused_imports)]
use std::collections::HashSet;
use gpui::*;
use fc_ui::navigation::tree::TreeNode;
use crate::database::{catalog_repo, catalog_repo::CatalogNode, sqlite_sys::Connection};
use crate::app::{MAX_DEPTH, NodeKind, TreeItem};
// @Description: 从数据库加载分组树（仅 catalog_node，资源不进入左侧树）
// @param db 数据库连接
// @return 分组树根节点集合
pub(crate) fn load_tree_items(db: &Connection) -> Vec<TreeItem> {
    match catalog_repo::list_all_nodes(db) {
        Ok(nodes) => build_tree_items(&nodes),
        Err(e) => {
            eprintln!("[toolbox] 加载分组失败: {e}");
            Vec::new()
        }
    }
}

// @Description: 把扁平的分组节点列表按父子关系构建成树（保持排序顺序）
// @param nodes 扁平分组节点列表
// @return 分组树根节点集合
pub(crate) fn build_tree_items(nodes: &[CatalogNode]) -> Vec<TreeItem> {
    fn build(nodes: &[CatalogNode], parent_id: Option<i64>) -> Vec<TreeItem> {
        nodes
            .iter()
            .filter(|node| node.parent_id == parent_id)
            .map(|node| TreeItem {
                id: node.id.to_string(),
                label: node.name.clone(),
                children: build(nodes, Some(node.id)),
                kind: NodeKind::Group,
            })
            .collect()
    }
    build(nodes, None)
}

// @Description: 递归查找目录节点
// @param items 目录节点集合
// @param id 目标节点 id
// @return 命中的节点
pub(crate) fn find_item<'a>(items: &'a [TreeItem], id: &str) -> Option<&'a TreeItem> {
    for item in items {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find_item(&item.children, id) {
            return Some(found);
        }
    }
    None
}

// @Description: 递归查找可变目录节点
// @param items 目录节点集合
// @param id 目标节点 id
// @return 命中的可变节点
pub(crate) fn find_item_mut<'a>(items: &'a mut [TreeItem], id: &str) -> Option<&'a mut TreeItem> {
    for item in items.iter_mut() {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find_item_mut(&mut item.children, id) {
            return Some(found);
        }
    }
    None
}

// @Description: 计算节点层级（根分组为 0）
// @param items 目录节点集合
// @param id 目标节点 id
// @return 节点层级
pub(crate) fn depth_of(items: &[TreeItem], id: &str) -> Option<usize> {
    fn walk(items: &[TreeItem], id: &str, depth: usize) -> Option<usize> {
        for item in items {
            if item.id == id {
                return Some(depth);
            }
            if let Some(found) = walk(&item.children, id, depth + 1) {
                return Some(found);
            }
        }
        None
    }
    walk(items, id, 0)
}

// @Description: 查找节点从根到自身的标签路径
// @param items 目录节点集合
// @param id 目标节点 id
// @return 标签路径
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn find_path(items: &[TreeItem], id: &str) -> Option<Vec<String>> {
    for item in items {
        if item.id == id {
            return Some(vec![item.label.clone()]);
        }
        if let Some(mut path) = find_path(&item.children, id) {
            path.insert(0, item.label.clone());
            return Some(path);
        }
    }
    None
}

// @Description: 判断某节点下是否还能继续创建子分组（受层级与节点类型限制）
//               仅目录分组（Group）可创建子分组，资源节点不可
// @param items 目录节点集合
// @param parent_id 父节点 id
// @return 是否允许创建
pub(crate) fn can_create_child(items: &[TreeItem], parent_id: &str) -> bool {
    let Some(item) = find_item(items, parent_id) else {
        return false;
    };
    if !matches!(item.kind, NodeKind::Group) {
        return false;
    }
    depth_of(items, parent_id).is_some_and(|depth| depth + 1 < MAX_DEPTH)
}

// @Description: 在指定父节点下插入子节点
// @param items 目录节点集合
// @param parent_id 父节点 id
// @param child 待插入的子节点
// @return 是否插入成功
pub(crate) fn insert_child(items: &mut [TreeItem], parent_id: &str, child: &TreeItem) -> bool {
    for item in items.iter_mut() {
        if item.id == parent_id {
            item.children.push(child.clone());
            return true;
        }
        if insert_child(&mut item.children, parent_id, child) {
            return true;
        }
    }
    false
}

// @Description: 删除节点（含其所有子节点）
// @param items 目录节点集合
// @param id 目标节点 id
// @return 被删除的节点子树
pub(crate) fn remove_node(items: &mut Vec<TreeItem>, id: &str) -> Option<TreeItem> {
    if let Some(index) = items.iter().position(|item| item.id == id) {
        return Some(items.remove(index));
    }
    for item in items.iter_mut() {
        if let Some(removed) = remove_node(&mut item.children, id) {
            return Some(removed);
        }
    }
    None
}

// @Description: 收集子树中的全部节点 id
// @param item 子树根节点
// @param out 收集结果
pub(crate) fn collect_ids(item: &TreeItem, out: &mut Vec<String>) {
    out.push(item.id.clone());
    for child in &item.children {
        collect_ids(child, out);
    }
}

// @Description: 统计节点总数
// @param items 目录节点集合
// @return 节点数量
pub(crate) fn count_nodes(items: &[TreeItem]) -> usize {
    items
        .iter()
        .map(|item| 1 + count_nodes(&item.children))
        .sum()
}

// @Description: 收集所有含子节点的目录 id，用于默认展开
// @param items 目录节点
// @param out 收集结果
pub(crate) fn collect_expanded(items: &[TreeItem], out: &mut HashSet<String>) {
    for item in items {
        if !item.children.is_empty() {
            out.insert(item.id.clone());
            collect_expanded(&item.children, out);
        }
    }
}

// @Description: 生成同级节点中唯一的默认名称
// @param items 目录节点集合
// @param parent 父节点 id（None 表示根目录）
// @param base 基础名称
// @return 唯一名称
pub(crate) fn unique_child_name(items: &[TreeItem], parent: Option<&str>, base: &str) -> String {
    let siblings: &[TreeItem] = match parent {
        Some(parent_id) => find_item(items, parent_id)
            .map(|item| item.children.as_slice())
            .unwrap_or(&[]),
        None => items,
    };

    if !siblings.iter().any(|item| item.label == base) {
        return base.to_string();
    }
    for suffix in 2..1000 {
        let candidate = format!("{base} {suffix}");
        if !siblings.iter().any(|item| item.label == candidate) {
            return candidate;
        }
    }
    format!("{base} {}", siblings.len() + 1)
}

#[cfg(test)]
mod tests;
