use super::*;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(crate) struct Snapshot {
    tabs: Vec<SavedTab>,
    active: usize,
    width: f32,
    height: f32,
    x: f32,
    y: f32,
}

#[derive(Serialize, Deserialize)]
struct SavedTab {
    #[serde(default)]
    name: Option<String>,
    layout: Layout,
    profile: usize,
    active: usize,
    panes: Vec<SavedPane>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedPane {
    pub id: Uuid,
    pub cwd: Option<PathBuf>,
    pub remote: Option<Remote>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Remote {
    pub id: Uuid,
    pub host: String,
    pub username: Option<String>,
    pub port: Option<u16>,
    pub nickname: String,
    #[serde(default)]
    pub proxy_jump: Option<String>,
}

impl Remote {
    pub fn from_profile(p: &core_model::SftpProfile) -> Self {
        Self {
            id: p.id,
            host: p.host.clone(),
            username: p.username.clone(),
            port: p.port,
            nickname: p.nickname.clone(),
            proxy_jump: p.proxy_jump.clone(),
        }
    }
    pub fn profile(&self, bridge: &BackendBridge) -> core_model::SftpProfile {
        let mut profile = bridge
            .list_bookmarks()
            .into_iter()
            .find(|p| {
                p.id == self.id
                    && p.protocol == core_model::ProtocolKind::Sftp
                    && p.host == self.host
                    && p.port == self.port
                    && p.username == self.username
            })
            .unwrap_or_else(|| {
                let mut p = core_model::SftpProfile::new(&self.host);
                p.username = self.username.clone();
                p.port = self.port;
                p.nickname = self.nickname.clone();
                p
            });
        if self.proxy_jump.is_some() {
            profile.proxy_jump.clone_from(&self.proxy_jump);
        }
        profile
    }
}

fn path() -> PathBuf {
    Preferences::path().with_file_name("workspace.json")
}
// Keep the original top-level window fields readable by earlier releases.
#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct LayoutFile<T> {
    #[serde(flatten)]
    first: T,
    #[serde(default)]
    windows: Vec<T>,
}

thread_local! {
    static SNAPSHOTS: std::cell::RefCell<Vec<(gpui::WindowId, Snapshot)>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Snapshot {
    fn valid(&self) -> bool {
        !self.tabs.is_empty()
            && self
                .tabs
                .iter()
                .all(|t| t.layout.valid(t.panes.len()) && t.active < t.panes.len())
    }

    pub(crate) fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            gpui::point(px(self.x), px(self.y)),
            gpui::size(px(self.width.max(960.)), px(self.height.max(620.))),
        )
    }
}

pub(crate) fn windows() -> Vec<Snapshot> {
    let Ok(bytes) = std::fs::read(path()) else {
        return vec![];
    };
    let Ok(layout) = serde_json::from_slice::<LayoutFile<Snapshot>>(&bytes) else {
        return vec![];
    };
    std::iter::once(layout.first)
        .chain(layout.windows)
        .filter(Snapshot::valid)
        .collect()
}

fn save_window(id: gpui::WindowId, data: Snapshot) -> anyhow::Result<()> {
    SNAPSHOTS.with_borrow_mut(|cache| {
        if let Some((_, previous)) = cache.iter_mut().find(|(key, _)| *key == id) {
            *previous = data;
        } else {
            cache.push((id, data));
        }
        let mut saved = cache.iter().map(|(_, s)| s).filter(|s| !s.tabs.is_empty());
        let first = saved.next().unwrap_or(&cache[0].1);
        appearance::write_json(
            path(),
            &LayoutFile {
                first,
                windows: saved.collect(),
            },
        )
    })
}

pub(super) fn forget_window(id: gpui::WindowId) {
    SNAPSHOTS.with_borrow_mut(|cache| cache.retain(|(key, _)| *key != id));
}

impl Workspace {
    pub(super) fn checkpoint(&mut self, w: &Window) {
        if !self.prefs.restore {
            return;
        }
        let b = w.window_bounds().get_bounds();
        let data = Snapshot {
            width: b.size.width.into(),
            height: b.size.height.into(),
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            active: self.active,
            tabs: self
                .tabs
                .iter()
                .map(|tab| SavedTab {
                    name: tab.name.clone(),
                    layout: tab.layout.clone(),
                    active: tab.active,
                    profile: tab.profile,
                    panes: tab
                        .panes
                        .iter()
                        .map(|p| SavedPane {
                            id: p.session.id,
                            cwd: p.shell.cwd.clone(),
                            remote: p.remote.clone(),
                        })
                        .collect(),
                })
                .collect(),
        };
        if let Err(e) = save_window(self.main_window.window_id(), data) {
            self.error = Some(tf!("布局保存失败 · {e}", "Could not save layout · {e}"))
        }
    }
    pub(super) fn restore_tabs(&mut self, saved: Snapshot, cx: &mut Context<Self>) {
        let mut restarted = 0;
        for tab in saved.tabs {
            let mut panes = Vec::new();
            for pane in &tab.panes {
                let restored = self.open_pane(&Action::Tab, Some(pane), cx).or_else(|_| {
                    restarted += 1;
                    let cwd = pane
                        .cwd
                        .clone()
                        .filter(|d| pane.remote.is_none() && d.is_dir());
                    self.open_pane(&Action::Restart(cwd), None, cx)
                });
                if let Ok(p) = restored {
                    panes.push(p)
                }
            }
            if panes.is_empty() {
                continue;
            }
            let layout = if tab.panes.len() == panes.len() {
                tab.layout
            } else {
                let mut tree = Layout::Pane(0);
                for i in 1..panes.len() {
                    tree.split(i - 1, i, false)
                }
                tree
            };
            self.tabs.push(Tab {
                name: tab.name,
                profile: if tab.profile < self.prefs.profiles.len() {
                    tab.profile
                } else {
                    0
                },
                layout,
                active: tab.active.min(panes.len() - 1),
                panes,
            });
        }
        if !self.tabs.is_empty() {
            self.active = saved.active.min(self.tabs.len() - 1);
            self.prefs.selected = self.tabs[self.active].profile;
            if restarted > 0 {
                self.error = Some(tf!(
                    "已恢复布局 · {restarted} 个会话已结束或不可用，已改为新本地终端",
                    "Layout restored · {restarted} unavailable sessions replaced with new local shells"
                ))
            }
        }
    }
    pub(super) fn toggle_restore(&mut self) {
        self.prefs.restore = !self.prefs.restore;
        for p in self.tabs.iter().flat_map(|t| &t.panes) {
            p.session.persist(self.prefs.restore)
        }
        if !self.prefs.restore {
            SNAPSHOTS.with_borrow_mut(Vec::clear);
            let _ = std::fs::remove_file(path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_layout_and_multiple_windows_with_custom_names_round_trip() {
        let legacy = serde_json::json!({
            "active":0, "x":10, "y":10, "width":1100, "height":700,
            "tabs":[{"layout":{"Pane":0},"profile":1,"active":0,
                     "panes":[{"id":Uuid::new_v4(),"cwd":"/tmp","remote":null}]}]
        });
        let mut file: LayoutFile<Snapshot> = serde_json::from_value(legacy.clone()).unwrap();
        assert!(file.first.valid() && file.windows.is_empty());
        assert!(file.first.tabs[0].name.is_none());
        let mut second: Snapshot = serde_json::from_value(legacy).unwrap();
        second.tabs[0].name = Some("工作台".into());
        second.tabs[0].panes[0].id = Uuid::new_v4();
        second.x += 24.;
        file.windows.push(second);
        let saved = serde_json::to_vec(&LayoutFile {
            first: &file.first,
            windows: file.windows.iter().collect(),
        })
        .unwrap();
        let loaded: LayoutFile<Snapshot> = serde_json::from_slice(&saved).unwrap();
        assert_eq!(loaded.windows.len(), 1);
        assert_eq!(loaded.windows[0].x, 34.);
        assert_eq!(loaded.windows[0].tabs[0].name.as_deref(), Some("工作台"));
        assert_ne!(
            loaded.first.tabs[0].panes[0].id,
            loaded.windows[0].tabs[0].panes[0].id
        );
    }
}
