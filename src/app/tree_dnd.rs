//! 目录树拖拽移动的数据模型与纯逻辑。
//! 设计参考了 open-gpui-ui-components 的 TreeMove/TreeDropPosition/controlled move 思路，
//! 但不依赖其 GPUI 生态，保持当前 fc-gpui 项目可直接使用。

use crate::app::{MAX_DEPTH, TreeItem, collect_ids, find_item};

/// drop 相对目标节点的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeDropPosition {
    /// 放到目标节点之前（同级）
    Before,
    /// 放到目标节点内部（成为子节点）
    Inside,
    /// 放到目标节点之后（同级）
    After,
}

/// 一次受控的树移动载荷。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TreeMove {
    pub source_id: String,
    pub target_parent_id: Option<String>,
    pub target_index: usize,
}

/// 节点在父节点中的位置信息。
#[derive(Clone, Debug, PartialEq, Eq)]
struct ItemLocation {
    parent_id: Option<String>,
    index: usize,
    depth: usize,
}

/// 定位节点，返回父 id、同级下标和深度。
fn locate(items: &[TreeItem], id: &str, parent_id: Option<String>, depth: usize) -> Option<ItemLocation> {
    for (index, item) in items.iter().enumerate() {
        if item.id == id {
            return Some(ItemLocation { parent_id, index, depth });
        }
        if let Some(found) = locate(&item.children, id, Some(item.id.clone()), depth + 1) {
            return Some(found);
        }
    }
    None
}

/// 计算子树最大高度：叶子为 1。
fn subtree_height(item: &TreeItem) -> usize {
    item.children
        .iter()
        .map(subtree_height)
        .max()
        .unwrap_or(0)
        + 1
}

/// 根据 drop 目标解析合法的移动载荷。
/// 会拒绝移动到自身、自身子孙，以及超过 MAX_DEPTH 的情况。
pub(crate) fn resolve_drop_target(
    items: &[TreeItem],
    source_id: &str,
    target_id: &str,
    position: TreeDropPosition,
) -> Option<TreeMove> {
    if source_id == target_id {
        return None;
    }
    let source = find_item(items, source_id)?;
    let source_loc = locate(items, source_id, None, 0)?;
    let target = find_item(items, target_id)?;
    let target_loc = locate(items, target_id, None, 0)?;

    let mut subtree = Vec::new();
    collect_ids(source, &mut subtree);
    if subtree.iter().any(|id| id == target_id) {
        return None;
    }

    let (parent_id, index, new_depth) = match position {
        TreeDropPosition::Inside => {
            (Some(target_id.to_string()), target.children.len(), target_loc.depth + 1)
        }
        TreeDropPosition::Before => {
            (target_loc.parent_id.clone(), target_loc.index, target_loc.depth)
        }
        TreeDropPosition::After => {
            (
                target_loc.parent_id.clone(),
                target_loc.index + 1,
                target_loc.depth,
            )
        }
    };

    // 源节点及其子树移动后不能超出最大层级。
    if new_depth + subtree_height(source) - 1 > MAX_DEPTH {
        return None;
    }

    // 同级移动且源在目标之前时，remove 后目标下标会前移一位。
    let mut target_index = index;
    if source_loc.parent_id == parent_id && source_loc.index < target_index {
        target_index -= 1;
    }

    Some(TreeMove {
        source_id: source_id.to_string(),
        target_parent_id: parent_id,
        target_index,
    })
}

/// 取得指定父节点下的可变子节点列表。
#[cfg_attr(not(test), allow(dead_code))]
fn children_mut_for_parent<'a>(
    items: &'a mut Vec<TreeItem>,
    parent_id: Option<&str>,
) -> Option<&'a mut Vec<TreeItem>> {
    let Some(parent_id) = parent_id else {
        return Some(items);
    };
    for item in items.iter_mut() {
        if item.id == parent_id {
            return Some(&mut item.children);
        }
        if let Some(found) = children_mut_for_parent(&mut item.children, Some(parent_id)) {
            return Some(found);
        }
    }
    None
}

/// 把一次受控移动应用到内存树（当前主要用于测试与后续本地预览）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn apply_tree_move(items: &mut Vec<TreeItem>, mv: &TreeMove) -> bool {
    fn apply_inner(items: &mut Vec<TreeItem>, mv: &TreeMove) -> Option<()> {
        let source_loc = locate(items, &mv.source_id, None, 0)?;
        let source = if source_loc.parent_id.is_none() {
            let ix = items.iter().position(|item| item.id == mv.source_id)?;
            items.remove(ix)
        } else {
            let parent_children = children_mut_for_parent(items, source_loc.parent_id.as_deref())?;
            let ix = parent_children
                .iter()
                .position(|item| item.id == mv.source_id)?;
            parent_children.remove(ix)
        };

        let Some(target_children) = children_mut_for_parent(items, mv.target_parent_id.as_deref()) else {
            // 目标父节点不存在或已被移动，回滚插入
            if let Some(old_parent) = source_loc.parent_id.as_deref() {
                let children = children_mut_for_parent(items, Some(old_parent))?;
                children.insert(source_loc.index, source);
            } else {
                items.insert(source_loc.index, source);
            }
            return None;
        };

        let index = mv.target_index.min(target_children.len());
        target_children.insert(index, source);
        Some(())
    }

    apply_inner(items, mv).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::TreeItem;

    fn tree() -> Vec<TreeItem> {
        vec![
            TreeItem::group("a", "A", vec![TreeItem::group("a1", "A1", vec![])]),
            TreeItem::group("b", "B", vec![]),
        ]
    }

    #[test]
    fn resolve_rejects_self_and_descendant() {
        let items = tree();
        assert!(resolve_drop_target(&items, "a", "a", TreeDropPosition::Inside).is_none());
        assert!(resolve_drop_target(&items, "a", "a1", TreeDropPosition::Inside).is_none());
    }

    #[test]
    fn resolve_rejects_depth_over_limit() {
        let items = tree();
        // a1 移入 a 的子节点 a1 下：深度 2 + 子树高度 1 = 3，但目标是自身所以被拒。
        // 构造一个三层节点，再把根移到其内部会超三层。
        let deep = vec![TreeItem::group(
            "r",
            "R",
            vec![TreeItem::group(
                "l1",
                "L1",
                vec![TreeItem::group("l2", "L2", vec![])],
            )],
        )];
        assert!(resolve_drop_target(&deep, "r", "l2", TreeDropPosition::Inside).is_none());
        // source 未使用，避免 unused
        let _ = items;
    }

    #[test]
    fn apply_move_across_parents() {
        let mut items = tree();
        let mv = resolve_drop_target(&items, "b", "a", TreeDropPosition::Inside).unwrap();
        assert!(apply_tree_move(&mut items, &mv));
        let a = find_item(&items, "a").unwrap();
        assert_eq!(a.children.len(), 2);
        assert_eq!(a.children[1].id, "b");
    }

    #[test]
    fn apply_reorder_in_same_parent() {
        let mut items = tree();
        let mv = resolve_drop_target(&items, "a", "b", TreeDropPosition::After).unwrap();
        assert!(apply_tree_move(&mut items, &mv));
        assert_eq!(items[0].id, "b");
        assert_eq!(items[1].id, "a");
    }
}
