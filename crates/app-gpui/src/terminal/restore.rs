use super::*;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    tabs: Vec<SavedTab>,
    active: usize,
    width: f32,
    height: f32,
    x: f32,
    y: f32,
}

#[derive(Serialize, Deserialize)]
struct SavedTab {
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
}

impl Remote {
    pub fn from_profile(p: &core_model::SftpProfile) -> Self {
        Self {
            id: p.id,
            host: p.host.clone(),
            username: p.username.clone(),
            port: p.port,
            nickname: p.nickname.clone(),
        }
    }
    pub fn profile(&self, bridge: &BackendBridge) -> core_model::SftpProfile {
        bridge
            .list_bookmarks()
            .into_iter()
            .find(|p| {
                p.id == self.id
                    && !p.is_s3()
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
            })
    }
}

fn path() -> PathBuf {
    Preferences::path().with_file_name("workspace.json")
}
fn snapshot() -> Option<Snapshot> {
    let mut s: Snapshot = serde_json::from_slice(&std::fs::read(path()).ok()?).ok()?;
    if s.tabs
        .iter()
        .any(|t| !t.layout.valid(t.panes.len()) || t.active >= t.panes.len())
    {
        return None;
    }
    for t in &mut s.tabs {
        if t.profile == usize::MAX {
            t.profile = 0;
        }
    }
    Some(s)
}
pub fn bounds() -> Option<Bounds<Pixels>> {
    let s = snapshot()?;
    Some(Bounds::new(
        gpui::point(px(s.x), px(s.y)),
        gpui::size(px(s.width.max(960.)), px(s.height.max(620.))),
    ))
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
        if let Err(e) = appearance::write_json(path(), &data) {
            self.error = Some(tf!("布局保存失败 · {e}", "Could not save layout · {e}"))
        }
    }
    pub(super) fn restore_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = snapshot() else { return };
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
                profile: tab.profile.min(self.prefs.profiles.len().saturating_sub(1)),
                layout,
                active: tab.active.min(panes.len() - 1),
                panes,
            });
        }
        if !self.tabs.is_empty() {
            self.active = saved.active.min(self.tabs.len() - 1);
            self.prefs.selected = self.tabs[self.active].profile;
            if restarted > 0 {
                self.error = Some(tf!("已恢复布局 · {restarted} 个会话已结束或不可用，已改为新本地终端", "Layout restored · {restarted} unavailable sessions replaced with new local shells"
                ))
            }
        }
    }
    pub(super) fn toggle_restore(&mut self) {
        self.prefs.restore = !self.prefs.restore;
        for p in self.tabs.iter().flat_map(|t| &t.panes) {
            p.session.persist(self.prefs.restore)
        }
        if !self.prefs.restore && path().exists() {
            let _ = std::fs::remove_file(path());
        }
    }
}
