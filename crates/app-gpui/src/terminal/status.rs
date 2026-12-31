//! Global footer preferences, independent of per-host terminal profiles.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Item {
    Host,
    Path,
    Command,
    Font,
    Cpu,
    Memory,
    Disk,
    Swap,
    Download,
    Upload,
}
impl Item {
    pub const METRICS: [Self; 6] = [
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Download,
        Self::Upload,
        Self::Swap,
    ];
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Style {
    #[default]
    Trend,
    Meter,
    Plain,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Capacity {
    #[default]
    Percent,
    Free,
    Both,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Status {
    hidden: Vec<Item>,
    pub style: Style,
    pub disk: Capacity,
    pub compact: bool,
    /// Keep metric selections intact while collapsing the graphs into one button.
    pub expanded: bool,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            hidden: vec![Item::Font],
            style: Style::default(),
            disk: Capacity::default(),
            compact: true,
            expanded: false,
        }
    }
}

pub(super) fn elapsed_label(elapsed: std::time::Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds >= 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}.{:01}s", seconds, elapsed.subsec_millis() / 100)
    }
}

/// Only shorten a local home prefix on a complete path component. A remote
/// path that happens to use the same username belongs to another machine.
pub(super) fn path_label(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|dir| path.strip_prefix(dir).ok()) {
        Some(p) if p.as_os_str().is_empty() => "~".into(),
        Some(p) => format!("~/{}", p.display()),
        None => path.to_string_lossy().into_owned(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Probe {
    All,
    Disk,
    Counters,
}

impl Status {
    pub fn probe(&self) -> Option<Probe> {
        match (
            self.shows(Item::Disk),
            self.metrics().any(|m| m != Item::Disk),
        ) {
            (true, true) => Some(Probe::All),
            (true, false) => Some(Probe::Disk),
            (false, true) => Some(Probe::Counters),
            (false, false) => None,
        }
    }

    pub fn shows(&self, item: Item) -> bool {
        !self.hidden.contains(&item)
    }
    pub fn toggle(&mut self, item: Item) {
        if self.shows(item) {
            self.hidden.push(item);
        } else {
            self.hidden.retain(|&i| i != item);
        }
    }
    pub fn metrics(&self) -> impl Iterator<Item = Item> + '_ {
        Item::METRICS.into_iter().filter(|&item| self.shows(item))
    }
    pub fn height(&self) -> f32 {
        if self.compact { 24. } else { 28. }
    }
}

pub(super) fn meter(percent: f64, color: gpui::Rgba) -> gpui::Div {
    div()
        .flex_none()
        .w(px(32.))
        .h(px(4.))
        .rounded(px(2.))
        .bg(theme::tint(color, 0.19))
        .child(
            div()
                .h_full()
                .w(gpui::relative((percent / 100.).clamp(0., 1.) as f32))
                .rounded(px(2.))
                .bg(color),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_fits_the_compact_bar() {
        use std::time::Duration;
        assert_eq!(elapsed_label(Duration::from_millis(1245)), "1.2s");
        assert_eq!(elapsed_label(Duration::from_millis(59999)), "59.9s");
        assert_eq!(elapsed_label(Duration::from_secs(61)), "1m 01s");
    }

    #[test]
    fn only_the_local_home_directory_is_abbreviated() {
        use std::path::Path;
        let home = Some(Path::new("/Users/dev"));
        for (path, label) in [
            ("/Users/dev", "~"),
            ("/Users/dev/工作", "~/工作"),
            ("/Users/dev2", "/Users/dev2"),
            ("/", "/"),
        ] {
            assert_eq!(path_label(Path::new(path), home), label);
            assert_eq!(path_label(Path::new(path), None), path);
        }
    }
    #[test]
    fn an_explicit_status_bar_configuration_survives_an_upgrade() {
        let old: Status =
            serde_json::from_str(r#"{"hidden":[],"compact":false,"style":"trend"}"#).unwrap();
        assert!(old.shows(Item::Font));
        assert_eq!(old.height(), 28.);
        assert!(!old.expanded);
    }

    #[test]
    fn defaults_and_individual_choices_survive_save() {
        let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
        let bar = &mut prefs.status;
        assert_eq!(bar.metrics().count(), 6);
        assert!(bar.probe() == Some(Probe::All));
        bar.toggle(Item::Disk);
        assert!(bar.probe() == Some(Probe::Counters));
        bar.toggle(Item::Disk);
        assert!(!bar.expanded);
        bar.expanded = true;
        bar.compact = true;
        bar.disk = Capacity::Both;
        bar.style = Style::Meter;
        bar.toggle(Item::Path);
        for i in Item::METRICS {
            bar.toggle(i);
        }
        assert!(bar.probe().is_none());
        bar.toggle(Item::Disk);
        let saved: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert!(saved.status.expanded);
        assert!(!saved.status.shows(Item::Path));
        assert!(saved.status.metrics().eq([Item::Disk]));
        assert!(saved.status.probe() == Some(Probe::Disk));
        assert!(saved.status.disk == Capacity::Both && saved.status.style == Style::Meter);
        assert_eq!(saved.status.height(), 24.);
    }
}
