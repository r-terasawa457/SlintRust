//! Flattened hierarchical tree model supporting 10,000+ nodes, search filtering, and keyboard navigation.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub id: u32,
    pub parent_id: Option<u32>,
    pub label: String,
    pub meta: String,
    pub children: Vec<u32>,
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleTreeRow {
    pub id: u32,
    pub depth: u16,
    pub label: String,
    pub meta: String,
    pub has_children: bool,
    pub expanded: bool,
}

#[derive(Debug, Clone)]
pub struct TreeModelState {
    nodes: HashMap<u32, TreeNode>,
    roots: Vec<u32>,
    visible: Vec<VisibleTreeRow>,
    selected_id: Option<u32>,
    filter_query: String,
}

impl Default for TreeModelState {
    fn default() -> Self {
        Self::from_sample_project()
    }
}

impl TreeModelState {
    pub fn from_sample_project() -> Self {
        let mut state = Self {
            nodes: HashMap::new(),
            roots: Vec::new(),
            visible: Vec::new(),
            selected_id: Some(1),
            filter_query: String::new(),
        };

        let mut next_id = 1u32;
        let mut add = |parent: Option<u32>, label: &str, meta: &str, expanded: bool| -> u32 {
            let id = next_id;
            next_id += 1;
            let node = TreeNode {
                id,
                parent_id: parent,
                label: label.to_string(),
                meta: meta.to_string(),
                children: Vec::new(),
                expanded,
            };
            state.nodes.insert(id, node);
            if let Some(pid) = parent {
                if let Some(p) = state.nodes.get_mut(&pid) {
                    p.children.push(id);
                }
            } else {
                state.roots.push(id);
            }
            id
        };

        let root = add(None, "SlintRust", "workspace", true);
        let crates = add(Some(root), "crates", "2 crates", true);
        let ui_kit = add(Some(crates), "ui-kit", "reusable", true);
        let ui_kit_src = add(Some(ui_kit), "src", "6 files", true);
        add(Some(ui_kit_src), "command_registry.rs", "Rust", false);
        add(Some(ui_kit_src), "tab_manager.rs", "Rust", false);
        add(Some(ui_kit_src), "shell_state.rs", "Rust", false);
        add(Some(ui_kit_src), "tree_model.rs", "10k Tree", false);
        add(Some(ui_kit_src), "table_model.rs", "10k Grid", false);
        add(Some(ui_kit_src), "color_picker.rs", "HSV/WCAG", false);

        let ui_kit_ui = add(Some(ui_kit), "ui", "Slint 1.19", true);
        let shell_dir = add(Some(ui_kit_ui), "shell", "6 widgets", false);
        add(Some(shell_dir), "activity_bar.slint", "Slint", false);
        add(Some(shell_dir), "navigation_rail.slint", "Slint", false);
        add(Some(shell_dir), "multi_tab_bar.slint", "Slint", false);
        add(Some(shell_dir), "split_handle.slint", "Slint", false);

        let data_dir = add(Some(ui_kit_ui), "data", "2 widgets", true);
        add(Some(data_dir), "tree_view.slint", "Virtual", false);
        add(Some(data_dir), "data_grid.slint", "Virtual", false);

        let inputs_dir = add(Some(ui_kit_ui), "inputs", "7 widgets", false);
        add(Some(inputs_dir), "facet_filter_bar.slint", "Flexbox", false);
        add(Some(inputs_dir), "auto_suggest_box.slint", "IME-safe", false);
        add(Some(inputs_dir), "tag_input.slint", "Chips", false);
        add(Some(inputs_dir), "color_picker.slint", "HSV", false);
        add(Some(inputs_dir), "range_slider.slint", "2-thumb", false);
        add(Some(inputs_dir), "segmented_control.slint", "Tabs", false);
        add(Some(inputs_dir), "inline_edit.slint", "In-place", false);

        let apps = add(Some(root), "apps", "3 apps", true);
        let showcase = add(Some(apps), "ui-showcase", "Phase 4-2", true);
        add(Some(showcase), "main.rs", "CLI/GUI", false);
        add(Some(showcase), "controller.rs", "Model", false);
        add(Some(showcase), "snapshot.rs", "PNG", false);
        add(Some(apps), "desktop-patterns", "Phase 3", false);
        add(Some(apps), "ui-gallery", "Phase 2", false);

        let docs = add(Some(root), "docs", "KB", false);
        add(Some(docs), "component-gap-matrix.md", "Cat A", false);
        add(Some(docs), "practical-ui-patterns-catalog.md", "Cat B", false);
        add(Some(docs), "phase4-showcase-roadmap.md", "Roadmap", false);

        state.rebuild_visible();
        state
    }

    fn insert_node(
        &mut self,
        id: u32,
        parent: Option<u32>,
        label: String,
        meta: String,
        expanded: bool,
    ) -> u32 {
        self.nodes.insert(
            id,
            TreeNode {
                id,
                parent_id: parent,
                label,
                meta,
                children: Vec::new(),
                expanded,
            },
        );
        if let Some(pid) = parent {
            if let Some(p) = self.nodes.get_mut(&pid) {
                p.children.push(id);
            }
        } else {
            self.roots.push(id);
        }
        id
    }

    /// Generates a deterministic large hierarchical tree (e.g. 10,000 nodes) for virtualization benchmarks.
    pub fn from_large_benchmark(total_nodes: usize) -> Self {
        let target = total_nodes.max(10);
        let mut state = Self {
            nodes: HashMap::with_capacity(target),
            roots: Vec::new(),
            visible: Vec::new(),
            selected_id: Some(1),
            filter_query: String::new(),
        };

        let mut next_id = 1u32;
        let root = state.insert_node(
            next_id,
            None,
            format!("BenchmarkWorkspace ({target} nodes)"),
            "root".into(),
            true,
        );
        next_id += 1;

        let mut module_idx = 0usize;
        while state.nodes.len() < target {
            module_idx += 1;
            let mod_expanded = module_idx <= 4;
            let mod_id = state.insert_node(
                next_id,
                Some(root),
                format!("module_{module_idx:03}"),
                "pkg".into(),
                mod_expanded,
            );
            next_id += 1;
            for sub_idx in 1..=5 {
                if state.nodes.len() >= target {
                    break;
                }
                let sub_id = state.insert_node(
                    next_id,
                    Some(mod_id),
                    format!("sub_{module_idx:03}_{sub_idx:02}"),
                    "dir".into(),
                    mod_expanded && sub_idx <= 2,
                );
                next_id += 1;
                for file_idx in 1..=19 {
                    if state.nodes.len() >= target {
                        break;
                    }
                    state.insert_node(
                        next_id,
                        Some(sub_id),
                        format!("item_{module_idx:03}_{sub_idx:02}_{file_idx:02}.rs"),
                        format!("{} KB", (file_idx * 3 + sub_idx) % 97 + 1),
                        false,
                    );
                    next_id += 1;
                }
            }
        }

        state.rebuild_visible();
        state
    }

    pub fn total_node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn visible_rows(&self) -> &[VisibleTreeRow] {
        &self.visible
    }

    pub fn selected_id(&self) -> Option<u32> {
        self.selected_id
    }

    pub fn filter_query(&self) -> &str {
        &self.filter_query
    }

    pub fn set_filter(&mut self, query: &str) {
        self.filter_query = query.trim().to_string();
        self.rebuild_visible();
    }

    pub fn toggle_expand(&mut self, id: u32) {
        if let Some(node) = self.nodes.get_mut(&id)
            && !node.children.is_empty()
        {
            node.expanded = !node.expanded;
            self.rebuild_visible();
        }
    }

    pub fn expand_all(&mut self) {
        for node in self.nodes.values_mut() {
            if !node.children.is_empty() {
                node.expanded = true;
            }
        }
        self.rebuild_visible();
    }

    pub fn collapse_all(&mut self) {
        for node in self.nodes.values_mut() {
            if node.parent_id.is_some() {
                node.expanded = false;
            }
        }
        self.rebuild_visible();
    }

    pub fn select(&mut self, id: u32) {
        if self.nodes.contains_key(&id) {
            self.selected_id = Some(id);
        }
    }

    pub fn select_next(&mut self) {
        if self.visible.is_empty() {
            return;
        }
        let next_idx = match self
            .selected_id
            .and_then(|sel| self.visible.iter().position(|r| r.id == sel))
        {
            Some(pos) => (pos + 1).min(self.visible.len() - 1),
            None => 0,
        };
        self.selected_id = Some(self.visible[next_idx].id);
    }

    pub fn select_prev(&mut self) {
        if self.visible.is_empty() {
            return;
        }
        let prev_idx = match self
            .selected_id
            .and_then(|sel| self.visible.iter().position(|r| r.id == sel))
        {
            Some(pos) => pos.saturating_sub(1),
            None => 0,
        };
        self.selected_id = Some(self.visible[prev_idx].id);
    }

    /// Right-arrow behavior: expand collapsed branch, or move to first child if already expanded.
    pub fn expand_or_descend(&mut self) {
        let Some(id) = self.selected_id else { return };
        let Some(node) = self.nodes.get(&id) else { return };
        if node.children.is_empty() {
            return;
        }
        if !node.expanded {
            self.toggle_expand(id);
        } else if let Some(&first_child) = node.children.first() {
            self.selected_id = Some(first_child);
        }
    }

    /// Left-arrow behavior: collapse expanded branch, or jump to parent node.
    pub fn collapse_or_ascend(&mut self) {
        let Some(id) = self.selected_id else { return };
        let Some(node) = self.nodes.get(&id) else { return };
        if !node.children.is_empty() && node.expanded {
            self.toggle_expand(id);
        } else if let Some(parent_id) = node.parent_id {
            self.selected_id = Some(parent_id);
        }
    }

    fn rebuild_visible(&mut self) {
        self.visible.clear();
        let query_lc = self.filter_query.to_lowercase();

        let allowed: Option<HashSet<u32>> = if query_lc.is_empty() {
            None
        } else {
            let mut set = HashSet::new();
            for node in self.nodes.values() {
                if node.label.to_lowercase().contains(&query_lc)
                    || node.meta.to_lowercase().contains(&query_lc)
                {
                    let mut cursor = Some(node.id);
                    while let Some(cid) = cursor {
                        if !set.insert(cid) {
                            break;
                        }
                        cursor = self.nodes.get(&cid).and_then(|n| n.parent_id);
                    }
                }
            }
            Some(set)
        };

        let roots = self.roots.clone();
        for root_id in roots {
            self.visit(root_id, 0, allowed.as_ref());
        }
    }

    fn visit(&mut self, id: u32, depth: u16, allowed: Option<&HashSet<u32>>) {
        if let Some(set) = allowed
            && !set.contains(&id)
        {
            return;
        }
        let Some(node) = self.nodes.get(&id) else {
            return;
        };
        let has_children = !node.children.is_empty();
        let force_expand = allowed.is_some();
        let expanded = if force_expand {
            has_children
        } else {
            node.expanded
        };

        self.visible.push(VisibleTreeRow {
            id: node.id,
            depth,
            label: node.label.clone(),
            meta: node.meta.clone(),
            has_children,
            expanded,
        });

        if expanded {
            let children = node.children.clone();
            for child_id in children {
                self.visit(child_id, depth + 1, allowed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_benchmark_tree_generates_10k_nodes_and_flattens() {
        let mut tree = TreeModelState::from_large_benchmark(10_000);
        assert_eq!(tree.total_node_count(), 10_000);
        let initial_visible = tree.visible_rows().len();
        assert!(initial_visible < 1_000);

        tree.expand_all();
        assert_eq!(tree.visible_rows().len(), 10_000);

        tree.collapse_all();
        assert!(tree.visible_rows().len() < 200);
    }

    #[test]
    fn filter_preserves_ancestors_and_auto_expands() {
        let mut tree = TreeModelState::from_sample_project();
        tree.collapse_all();
        tree.set_filter("color_picker");
        assert!(tree.visible_rows().iter().any(|r| r.label == "SlintRust"));
        assert!(tree.visible_rows().iter().any(|r| r.label == "color_picker.rs"));
    }

    #[test]
    fn keyboard_navigation_moves_and_collapses() {
        let mut tree = TreeModelState::from_sample_project();
        let first_id = tree.visible_rows()[0].id;
        tree.select(first_id);
        tree.select_next();
        assert_ne!(tree.selected_id(), Some(first_id));
        tree.select_prev();
        assert_eq!(tree.selected_id(), Some(first_id));
    }
}
