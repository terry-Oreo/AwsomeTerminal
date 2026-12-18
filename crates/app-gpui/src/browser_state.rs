use core_model::{FileEntry, RemotePath};
use std::cmp::Ordering;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Size,
    Permissions,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

/// Zero-copy directory browser state holding `Arc<Vec<FileEntry>>` and a sorted/filtered index table.
pub struct BrowserState {
    pub current_dir: RemotePath,
    pub entries: Arc<Vec<FileEntry>>,
    pub visible_indices: Vec<usize>,
    pub selected_path: Option<RemotePath>,
    pub filter: String,
    pub sort_col: SortColumn,
    pub sort_order: SortOrder,
    pub show_hidden: bool,
}

impl BrowserState {
    pub fn new() -> Self {
        Self {
            current_dir: RemotePath::root(),
            entries: Arc::new(Vec::new()),
            visible_indices: Vec::new(),
            selected_path: None,
            filter: String::new(),
            sort_col: SortColumn::Name,
            sort_order: SortOrder::Asc,
            show_hidden: true,
        }
    }

    pub fn set_directory(&mut self, dir: RemotePath, entries: Vec<FileEntry>) {
        self.current_dir = dir;
        self.entries = Arc::new(entries);
        self.selected_path = None;
        self.rebuild_indices();
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.rebuild_indices();
    }

    pub fn toggle_sort(&mut self, col: SortColumn) {
        if self.sort_col == col {
            self.sort_order = match self.sort_order {
                SortOrder::Asc => SortOrder::Desc,
                SortOrder::Desc => SortOrder::Asc,
            };
        } else {
            self.sort_col = col;
            self.sort_order = SortOrder::Asc;
        }
        self.rebuild_indices();
    }

    pub fn visible_entry(&self, row: usize) -> Option<&FileEntry> {
        let idx = *self.visible_indices.get(row)?;
        self.entries.get(idx)
    }

    pub fn breadcrumbs(&self) -> Vec<(String, RemotePath)> {
        let mut out = vec![("/".to_string(), RemotePath::root())];
        let s = self.current_dir.as_str().trim_start_matches('/');
        if s.is_empty() || s == "." {
            return out;
        }
        let mut cur = RemotePath::root();
        for seg in s.split('/') {
            if seg.is_empty() {
                continue;
            }
            cur = cur.join(seg);
            out.push((seg.to_string(), cur.clone()));
        }
        out
    }

    pub fn rebuild_indices(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if !self.show_hidden && e.name.starts_with('.') {
                    return false;
                }
                if !needle.is_empty() && !e.name.to_lowercase().contains(&needle) {
                    return false;
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        let entries = &self.entries;
        let col = self.sort_col;
        let order = self.sort_order;
        indices.sort_by(|&a, &b| {
            let ea = &entries[a];
            let eb = &entries[b];
            // Directories first (Cyberduck style)
            let dir_ord = eb.is_dir_or_link_to_dir().cmp(&ea.is_dir_or_link_to_dir());
            if dir_ord != Ordering::Equal {
                return dir_ord;
            }
            let ord = match col {
                SortColumn::Name => ea.name.to_lowercase().cmp(&eb.name.to_lowercase()),
                SortColumn::Size => ea
                    .metadata
                    .size
                    .unwrap_or(0)
                    .cmp(&eb.metadata.size.unwrap_or(0)),
                SortColumn::Permissions => ea
                    .metadata
                    .permissions
                    .map(|p| p.mode_bits())
                    .unwrap_or(0)
                    .cmp(&eb.metadata.permissions.map(|p| p.mode_bits()).unwrap_or(0)),
                SortColumn::Modified => ea.metadata.mtime.cmp(&eb.metadata.mtime),
            };
            match order {
                SortOrder::Asc => ord,
                SortOrder::Desc => ord.reverse(),
            }
        });
        self.visible_indices = indices;
    }
}
