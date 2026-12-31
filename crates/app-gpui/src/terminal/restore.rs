use super::*;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(crate) struct Snapshot {
    #[serde(skip)]
    named: bool,
    tabs: Vec<SavedTab>,
    active: usize,
    width: f32,
    height: f32,
    x: f32,
    y: f32,
}

#[derive(Serialize, Deserialize)]
struct SavedTab {
    #[serde(default = "Uuid::new_v4")]
    mcp_id: Uuid,
    #[serde(default)]
    name: Option<String>,
    layout: Layout,
    profile: usize,
    #[serde(default)]
    profile_name: Option<String>,
    active: usize,
    panes: Vec<SavedPane>,
}

impl SavedTab {
    fn profile_index(&self, prefs: &Preferences, named: bool) -> usize {
        // Two profiles can legitimately share a palette name. Keep the saved
        // slot when its name still matches, even for a reusable layout.
        if named
            && let Some(name) = &self.profile_name
            && prefs
                .profiles
                .get(self.profile)
                .is_none_or(|p| &p.name != name)
            && let Some(index) = prefs.profiles.iter().position(|p| &p.name == name)
        {
            return index;
        }
        if self.profile < prefs.profiles.len() {
            self.profile
        } else if self
            .panes
            .get(self.active)
            .is_some_and(|p| p.remote.is_some())
        {
            prefs.remote_default_index()
        } else {
            prefs.local_default_index()
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedPane {
    #[serde(default)]
    mcp_id: Option<Uuid>,
    #[serde(default)]
    pub profile_route: Option<appearance::ProfileRoute>,
    pub id: Uuid,
    pub cwd: Option<PathBuf>,
    pub remote: Option<Remote>,
}

impl SavedPane {
    fn restored_mcp_id(&self, attached: Uuid) -> Option<Uuid> {
        self.mcp_id
            .filter(|id| !id.is_nil() && !attached.is_nil() && self.id == attached)
    }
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
    #[serde(default)]
    pub tmux: Option<String>,
    #[serde(default)]
    pub key_only: bool,
}

impl Remote {
    pub fn from_profile(p: &core_model::SftpProfile) -> Self {
        Self {
            id: p.id,
            tmux: None,
            key_only: p.ssh_key_only(),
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
        if self.key_only {
            profile.set_ssh_key_only(true);
        }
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
    pub(super) fn valid(&self) -> bool {
        !self.tabs.is_empty()
            && self
                .tabs
                .iter()
                .all(|t| t.layout.valid(t.panes.len()) && t.active < t.panes.len())
    }

    pub(super) fn as_template(&mut self) {
        self.named = true;
        for tab in &mut self.tabs {
            tab.mcp_id = Uuid::nil();
            for pane in &mut tab.panes {
                pane.id = Uuid::nil();
                pane.mcp_id = None;
            }
        }
    }

    pub(super) fn targets(&self) -> impl Iterator<Item = &Remote> {
        self.tabs
            .iter()
            .flat_map(|t| &t.panes)
            .filter_map(|p| p.remote.as_ref())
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
    pub(super) fn capture_layout(&self, w: &Window) -> Snapshot {
        let b = w.window_bounds().get_bounds();
        Snapshot {
            named: false,
            width: b.size.width.into(),
            height: b.size.height.into(),
            x: b.origin.x.into(),
            y: b.origin.y.into(),
            active: self.active,
            tabs: self
                .tabs
                .iter()
                .map(|tab| SavedTab {
                    mcp_id: tab.mcp_id,
                    name: tab.name.clone(),
                    layout: tab.layout.clone(),
                    active: tab.active,
                    profile: tab.profile,
                    profile_name: self.prefs.profiles.get(tab.profile).map(|p| p.name.clone()),
                    panes: tab
                        .panes
                        .iter()
                        .map(|p| SavedPane {
                            // A manually inferred SSH destination cannot be
                            // authenticated before the prompt replay completes.
                            mcp_id: (p.inferred_remote.is_none() && !p.exited).then_some(p.mcp_id),
                            profile_route: Some(p.profile_route),
                            id: p.session.id,
                            cwd: if p.remote.is_some() {
                                p.active_remote_cwd().cloned()
                            } else {
                                p.shell.cwd.clone()
                            },
                            remote: p.remote.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    pub(super) fn checkpoint(&mut self, w: &Window) {
        if !self.prefs.restore {
            return;
        }
        let data = self.capture_layout(w);
        if let Err(e) = save_window(self.main_window.window_id(), data) {
            self.terminal_error = Some(tf!("布局保存失败 · {e}", "Could not save layout · {e}"))
        }
    }
    // A named layout is reusable. Never attach to an existing PTY or copy its grants.
    fn reopen_pane(
        &mut self,
        pane: &SavedPane,
        named: bool,
        profile_index: usize,
        cx: &mut Context<Self>,
    ) -> std::io::Result<Pane> {
        if !named {
            let mut live = self.open_pane(&Action::Tab, Some(pane), profile_index, cx)?;
            if let Some(id) = pane.restored_mcp_id(live.session.id) {
                live.mcp_id = id;
            }
            return Ok(live);
        }
        let action = if let Some(remote) = &pane.remote {
            let bridge = self
                .backend(cx)
                .ok_or_else(|| std::io::Error::other("SSH backend unavailable"))?;
            let profile = remote.profile(&bridge);
            let cwd = pane.cwd.clone().filter(|p| p.is_absolute());
            let args = if let Some(name) = &remote.tmux {
                super::operations::tmux_args(&profile, name)?
            } else {
                proto_sftp::ssh_config::terminal_args(
                    &profile,
                    cwd.as_deref().and_then(|p| p.to_str()),
                )
            };
            Action::Ssh(args, Arc::new(profile), cwd, remote.tmux.clone())
        } else {
            Action::Restart(pane.cwd.clone().filter(|d| d.is_dir()))
        };
        let mut opened = self.open_pane(&action, None, profile_index, cx)?;
        // Named layouts resolve by profile name. Old numeric routes may refer
        // to a different profile after the user edits the profile list.
        if opened.profile_route.current() != profile_index
            || pane.profile_route.is_some_and(|route| route.pinned)
        {
            opened.profile_route.select(
                profile_index,
                pane.profile_route.is_some_and(|route| route.pinned),
            );
        }
        Ok(opened)
    }

    pub(super) fn restore_tabs(&mut self, saved: Snapshot, cx: &mut Context<Self>) {
        let mut restarted = 0;
        for tab in saved.tabs {
            let mut profile = tab.profile_index(&self.prefs, saved.named);
            let mut panes = Vec::new();
            for pane in &tab.panes {
                let restored = self
                    .reopen_pane(pane, saved.named, profile, cx)
                    .or_else(|_| {
                        restarted += 1;
                        let cwd = pane
                            .cwd
                            .clone()
                            .filter(|d| pane.remote.is_none() && d.is_dir());
                        // A disconnected single SSH session reopens as a fresh
                        // local shell. A split keeps its containing tab's profile.
                        if tab.panes.len() == 1 && pane.remote.is_some() {
                            profile = self.prefs.local_default_index();
                        }
                        self.open_pane(&Action::Restart(cwd), None, profile, cx)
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
                // Only the original PTY paired with its original tab may
                // retain access. Templates and replacement shells start fresh.
                mcp_id: if !saved.named
                    && !tab.mcp_id.is_nil()
                    && panes
                        .iter()
                        .any(|p| tab.panes.iter().any(|s| s.id == p.session.id))
                {
                    tab.mcp_id
                } else {
                    Uuid::new_v4()
                },
                name: tab.name,
                profile,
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
    fn saved_profile_preserves_duplicate_palette_names_and_resolves_missing_slots() {
        let mut prefs = Preferences::default();
        let second = prefs.add_profile();
        let mut tab = SavedTab {
            mcp_id: Uuid::new_v4(),
            name: None,
            layout: Layout::Pane(0),
            profile: second,
            profile_name: Some(prefs.name.clone()),
            active: 0,
            panes: vec![SavedPane {
                mcp_id: None,
                profile_route: None,
                id: Uuid::new_v4(),
                remote: None,
                cwd: None,
            }],
        };
        assert_eq!(tab.profile_index(&prefs, true), second);
        tab.profile = 99;
        assert_eq!(tab.profile_index(&prefs, true), 0);
        prefs.set_default_profile(false, 2);
        assert_eq!(tab.profile_index(&prefs, false), 2);
        tab.panes[0].remote = Some(Remote::from_profile(&core_model::SftpProfile::new("test")));
        assert_eq!(
            tab.profile_index(&prefs, false),
            prefs.remote_default_index()
        );
    }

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
        let pane = &mut file.first.tabs[0].panes[0];
        assert_eq!(pane.restored_mcp_id(pane.id), None);
        pane.mcp_id = Some(Uuid::new_v4());
        assert_eq!(pane.restored_mcp_id(pane.id), pane.mcp_id);
        assert_eq!(pane.restored_mcp_id(Uuid::new_v4()), None);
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
        let id = file.first.tabs[0].mcp_id;
        assert!(!id.is_nil());
        assert_eq!(loaded.first.tabs[0].mcp_id, id);
        assert_ne!(loaded.windows[0].tabs[0].mcp_id, id);
        file.first.as_template();
        assert!(file.first.tabs[0].mcp_id.is_nil());
        assert!(file.first.tabs[0].panes[0].id.is_nil());
        assert!(file.first.tabs[0].panes[0].mcp_id.is_none());
        assert_eq!(loaded.windows[0].x, 34.);
        assert_eq!(loaded.windows[0].tabs[0].name.as_deref(), Some("工作台"));
        assert_ne!(
            loaded.first.tabs[0].panes[0].id,
            loaded.windows[0].tabs[0].panes[0].id
        );
    }
}
