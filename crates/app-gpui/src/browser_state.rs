use core_model::{FileEntry, RemotePath};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

/// Bare names in the connection bar remain SSH hosts or aliases. The folder
/// editor also accepts a single relative component, such as "logs".
pub fn is_path_address(text: &str) -> bool {
    let text = text.trim();
    matches!(text, "." | "..")
        || text.starts_with('/')
        || text.starts_with("./")
        || text.starts_with("../")
        || (text.contains('/') && !text.contains(':'))
}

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
    // Index into the immutable directory snapshot. S3 keys and prefixes may share a path.
    pub selected: HashSet<usize>,
    anchor: Option<usize>,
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
            selected: HashSet::new(),
            anchor: None,
            filter: String::new(),
            sort_col: SortColumn::Name,
            sort_order: SortOrder::Asc,
            show_hidden: true,
        }
    }

    pub fn set_directory(&mut self, dir: RemotePath, entries: Vec<FileEntry>) {
        self.current_dir = dir;
        self.entries = Arc::new(entries);
        self.clear_selection();
        self.rebuild_indices();
    }

    pub fn set_filter(&mut self, filter: String) {
        self.clear_selection();
        self.filter = filter;
        self.rebuild_indices();
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        self.selected = self.visible_indices.iter().copied().collect();
        self.anchor = self.visible_indices.first().copied();
    }

    pub fn is_selected(&self, row: usize) -> bool {
        self.visible_indices
            .get(row)
            .is_some_and(|i| self.selected.contains(i))
    }

    pub fn select(&mut self, row: usize, toggle: bool, range: bool) {
        let Some(&index) = self.visible_indices.get(row) else {
            return;
        };
        if !toggle {
            self.selected.clear();
        }
        if range
            && let Some(anchor) = &self.anchor
            && let Some(start) = self.visible_indices.iter().position(|&i| i == *anchor)
        {
            for &i in &self.visible_indices[start.min(row)..=start.max(row)] {
                self.selected.insert(i);
            }
            return;
        }
        self.anchor = Some(index);
        if !toggle || !self.selected.remove(&index) {
            self.selected.insert(index);
        }
    }

    pub fn selected_entries(&self) -> Vec<FileEntry> {
        self.visible_indices
            .iter()
            .filter(|&i| self.selected.contains(i))
            .map(|&i| self.entries[i].clone())
            .collect()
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
        let needle = pattern(&self.filter);
        let mut indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if !self.show_hidden && e.name.starts_with('.') {
                    return false;
                }
                if !needle.as_ref().is_ok_and(|re| re.is_match(&e.name)) {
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

#[test]
fn selection_follows_visible_order_and_never_survives_filter_or_navigation() {
    let mut b = BrowserState::new();
    let entries = ["d", "c", "b", "a"]
        .into_iter()
        .map(|name| FileEntry {
            path: RemotePath::root().join(name),
            name: name.into(),
            kind: core_model::FileKind::File,
            resolved_kind: None,
            metadata: Default::default(),
        })
        .collect();
    b.set_directory(RemotePath::root(), entries);
    b.select(2, false, false);
    b.select(0, false, true);
    b.select(1, true, false);
    assert_eq!(
        b.selected_entries()
            .into_iter()
            .map(|e| e.name)
            .collect::<Vec<_>>(),
        ["a", "c"]
    );
    b.toggle_sort(SortColumn::Name);
    b.select(0, false, true);
    assert_eq!(b.selected.len(), 3);
    b.set_filter("a".into());
    assert!(b.selected.is_empty());
    b.select_all();
    assert_eq!(b.selected.len(), 1);
    b.set_directory(RemotePath::new("/other"), vec![]);
    assert!(b.selected.is_empty());
}

pub fn pattern(input: &str) -> Result<regex::Regex, regex::Error> {
    let input = input.trim();
    if let Some(regex) = input.strip_prefix("re:") {
        regex::Regex::new(regex)
    } else {
        regex::RegexBuilder::new(&regex::escape(input))
            .case_insensitive(true)
            .build()
    }
}

#[test]
fn path_addresses_keep_hosts_and_connection_urls_distinct() {
    for input in [
        "/",
        " /发布 文件 ",
        ".",
        "..",
        "./log",
        "../data",
        "a/b",
        "/a:b/c",
    ] {
        assert!(is_path_address(input), "{input}");
    }
    for input in [
        "",
        "prod",
        "example.org",
        "user@host",
        "sftp://host/dir",
        "ssh://host",
        "ftps://user@host/dir",
        "s3+https://host/bucket",
        "s3://bucket/a",
        "rclone://drive/docs",
    ] {
        assert!(!is_path_address(input), "{input}");
    }
}

#[test]
fn plain_filter_is_literal_and_regex_is_opt_in() {
    assert!(pattern("a.b").unwrap().is_match("A.B.pdf"));
    assert!(!pattern("a.b").unwrap().is_match("a-b.pdf"));
    assert!(pattern(r"re:^降雨.*\.csv$").unwrap().is_match("降雨01.csv"));
    assert!(pattern("re:[").is_err());
}

#[test]
fn object_and_prefix_with_identical_path_are_independently_selectable() {
    use core_model::FileKind;
    let mut browser = BrowserState::new();
    let entries = [FileKind::File, FileKind::Directory].map(|kind| FileEntry {
        path: RemotePath::new("/report"),
        name: "report".into(),
        kind,
        resolved_kind: None,
        metadata: Default::default(),
    });
    browser.set_directory(RemotePath::root(), entries.into());
    browser.select(1, false, false);
    assert!(!browser.is_selected(0));
    assert_eq!(browser.selected_entries().len(), 1);
    assert_eq!(browser.selected_entries()[0].kind, FileKind::File);
    browser.select(0, true, false);
    assert_eq!(browser.selected.len(), 2);
    browser.select(1, true, false);
    assert_eq!(browser.selected_entries()[0].kind, FileKind::Directory);
}
