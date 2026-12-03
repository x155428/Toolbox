#![allow(unused_imports)]
use super::*;
use crate::app::{NodeKind, TreeItem};
// @Description: 构建默认的多层级树形目录（最深三层，仅测试使用）
// @return 目录树根节点集合
#[cfg(test)]
fn default_tree_items() -> Vec<TreeItem> {
    vec![
        TreeItem::group(
            "docs",
            "文档",
            vec![
                TreeItem::group("docs/guide", "使用指南", vec![]),
                TreeItem::group("docs/faq", "常见问题", vec![]),
            ],
        ),
        TreeItem::group(
            "projects",
            "项目",
            vec![
                TreeItem::group(
                    "projects/toolbox",
                    "工具箱",
                    vec![
                        TreeItem::group("projects/toolbox/src", "源码", vec![]),
                        TreeItem::group("projects/toolbox/assets", "资源", vec![]),
                    ],
                ),
                TreeItem::group("projects/notes", "笔记", vec![]),
            ],
        ),
        TreeItem::group(
            "assets",
            "资源",
            vec![
                TreeItem::group("assets/images", "图片", vec![]),
                TreeItem::group("assets/fonts", "字体", vec![]),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        TreeItem, can_create_child, collect_ids, count_nodes, default_tree_items, depth_of,
        find_item, find_path, remove_node, unique_child_name,
    };

    #[test]
    fn default_tree_reaches_three_levels() {
        let items = default_tree_items();
        assert_eq!(depth_of(&items, "docs"), Some(0));
        assert_eq!(depth_of(&items, "projects/toolbox"), Some(1));
        assert_eq!(depth_of(&items, "projects/toolbox/src"), Some(2));
        assert_eq!(depth_of(&items, "missing"), None);
        assert_eq!(count_nodes(&items), 11);
    }

    #[test]
    fn child_creation_is_limited_to_three_levels() {
        let items = default_tree_items();
        assert!(can_create_child(&items, "projects"));
        assert!(can_create_child(&items, "projects/toolbox"));
        // 第三层节点不能再创建子分组
        assert!(!can_create_child(&items, "projects/toolbox/src"));
    }

    #[test]
    fn removing_a_node_removes_its_subtree() {
        let mut items = default_tree_items();
        let removed = remove_node(&mut items, "projects/toolbox").expect("node should exist");
        let mut ids = Vec::new();
        collect_ids(&removed, &mut ids);
        assert_eq!(ids.len(), 3);
        assert!(find_item(&items, "projects/toolbox").is_none());
        assert!(find_item(&items, "projects/toolbox/src").is_none());
        assert!(find_item(&items, "projects/notes").is_some());
    }

    #[test]
    fn unique_name_appends_suffix_for_siblings() {
        let mut items = default_tree_items();
        let name = unique_child_name(&items, Some("docs"), "新建分组");
        assert_eq!(name, "新建分组");
        items
            .iter_mut()
            .find(|item| item.id == "docs")
            .unwrap()
            .children
            .push(TreeItem::group("docs/new", name, vec![]));
        assert_eq!(
            unique_child_name(&items, Some("docs"), "新建分组"),
            "新建分组 2"
        );
    }

    #[test]
    fn find_path_returns_root_to_leaf_labels() {
        let items = default_tree_items();
        assert_eq!(
            find_path(&items, "projects/toolbox/src"),
            Some(vec![
                "项目".to_string(),
                "工具箱".to_string(),
                "源码".to_string()
            ])
        );
    }
}
