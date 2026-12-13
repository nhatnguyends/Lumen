//! Glass menus painted inside the dock; no system-menu visual mismatch.
use super::*;
use std::collections::HashSet;

pub(super) const EDIT_ID: usize = 201;
pub(super) const POPUP_KEY: u32 = WM_APP + 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Add,
    Items(Vec<String>),
    Rename(String),
    RecycleBinIcons(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PopupTarget {
    Toolbar(usize),
    Row(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToolbarIcon {
    Cut,
    Copy,
    Rename,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ToolbarButton {
    pub label: &'static str,
    pub action: Action,
    pub icon: ToolbarIcon,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Files,
    Folder,
    System(bool),
    Open(String),
    OpenMany(Vec<String>),
    Cut(String),
    CutMany(Vec<String>),
    Copy(String),
    CopyMany(Vec<String>),
    Delete(String),
    DeleteMany(Vec<String>),
    Reveal(String),
    Properties(String),
    EmptyRecycleBin(String),
    Rename(String),
    Icon(String),
    IconEmpty(String),
    IconFull(String),
    ResetIcon(String),
    ResetIconEmpty(String),
    ResetIconFull(String),
    Groups(String),
    GroupMany(Vec<String>),
    Ungroup(String),
    UngroupMany(Vec<String>),
    Remove(String),
    RemoveMany(Vec<String>),
    Save(String),
    Pin(String),
    PinMany(Vec<String>),
}

pub(super) struct Row {
    label: String,
    action: Action,
    icon: u8,
    enabled: bool,
    danger: bool,
}

pub(super) struct Popup {
    pub rect: [f32; 4],
    kind: Kind,
    title: String,
    subtitle: String,
    toolbar: Option<[ToolbarButton; 4]>,
    toolbar_tweens: [crate::motion::Tween; 4],
    rows: Vec<Row>,
    pub hover: Option<PopupTarget>,
    pub pressed: Option<PopupTarget>,
    hover_tweens: Vec<crate::motion::Tween>,
    open_alpha: crate::motion::Tween,
    open_scale: crate::motion::Tween,
    scroll: usize,
    slots: usize,
    pub edit: HWND,
    pub brush: HBRUSH,
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            if !self.edit.is_null() {
                DestroyWindow(self.edit);
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
        }
    }
}

impl Popup {
    fn list_top_offset(&self) -> f32 {
        if matches!(self.kind, Kind::Rename(_)) {
            110.
        } else if self.toolbar.is_some() {
            104.
        } else {
            60.
        }
    }
    fn toolbar_rect(&self, index: usize) -> Option<[f32; 4]> {
        if self.toolbar.is_none() || index >= 4 {
            return None;
        }
        let popup_w = self.rect[2] - self.rect[0];
        let btn_w = (popup_w - 16. - 12.) / 4.;
        let x0 = self.rect[0] + 8. + index as f32 * (btn_w + 4.);
        let y0 = self.rect[1] + 48.;
        Some([x0, y0, x0 + btn_w, y0 + 46.])
    }
    fn hit(&self, p: [f32; 2]) -> Option<PopupTarget> {
        if matches!(self.kind, Kind::Rename(_)) {
            return (p[0] >= self.rect[0] + 8.
                && p[0] <= self.rect[2] - 8.
                && p[1] >= self.rect[1] + 110.
                && p[1] < self.rect[3] - 8.)
                .then_some(PopupTarget::Row(0));
        }
        if let Some(tb) = &self.toolbar {
            if p[1] >= self.rect[1] + 48. && p[1] <= self.rect[1] + 94. {
                for (i, btn) in tb.iter().enumerate() {
                    if !btn.enabled {
                        continue;
                    }
                    if let Some(br) = self.toolbar_rect(i) {
                        if p[0] >= br[0] && p[0] <= br[2] && p[1] >= br[1] && p[1] <= br[3] {
                            return Some(PopupTarget::Toolbar(i));
                        }
                    }
                }
                return None;
            }
        }
        let list_top = self.rect[1] + self.list_top_offset();
        if p[0] < self.rect[0] + 8. || p[0] > self.rect[2] - 8. || p[1] < list_top {
            return None;
        }
        let row = ((p[1] - list_top) / 32.) as usize;
        let index = row + self.scroll;
        (row < self.slots && index < self.rows.len() && self.rows[index].enabled)
            .then_some(PopupTarget::Row(index))
    }
    pub(super) fn inside(&self, p: [f32; 2]) -> bool {
        p[0] >= self.rect[0] && p[0] <= self.rect[2] && p[1] >= self.rect[1] && p[1] <= self.rect[3]
    }
    pub(super) fn target_item_ids(&self) -> &[String] {
        match &self.kind {
            Kind::Items(ids) => ids.as_slice(),
            Kind::Add | Kind::Rename(_) | Kind::RecycleBinIcons(_) => &[],
        }
    }
    pub(super) fn target_item_id(&self) -> Option<&str> {
        match &self.kind {
            Kind::Items(ids) if ids.len() == 1 => Some(ids[0].as_str()),
            Kind::Rename(id) | Kind::RecycleBinIcons(id) => Some(id.as_str()),
            Kind::Items(_) | Kind::Add => None,
        }
    }
    pub(super) fn targets_item(&self, id: &str) -> bool {
        match &self.kind {
            Kind::Items(ids) => ids.iter().any(|x| x == id),
            Kind::Rename(target) | Kind::RecycleBinIcons(target) => target == id,
            Kind::Add => false,
        }
    }
    fn action_at(&self, target: PopupTarget) -> Option<Action> {
        match target {
            PopupTarget::Toolbar(i) => self
                .toolbar
                .as_ref()
                .and_then(|tb| tb.get(i))
                .filter(|b| b.enabled)
                .map(|b| b.action.clone()),
            PopupTarget::Row(i) => self
                .rows
                .get(i)
                .filter(|r| r.enabled)
                .map(|r| r.action.clone()),
        }
    }
    fn has_enabled_toolbar(&self) -> bool {
        self.toolbar
            .as_ref()
            .is_some_and(|tb| tb.iter().any(|b| b.enabled))
    }
    fn first_enabled_toolbar(&self) -> Option<usize> {
        self.toolbar
            .as_ref()
            .and_then(|tb| (0..4).find(|&i| tb[i].enabled))
    }
    fn last_enabled_toolbar(&self) -> Option<usize> {
        self.toolbar
            .as_ref()
            .and_then(|tb| (0..4).rev().find(|&i| tb[i].enabled))
    }
    fn scroll_row_into_view(&mut self, index: usize) {
        if self.slots == 0 {
            return;
        }
        if index < self.scroll {
            self.scroll = index;
        } else if index >= self.scroll + self.slots {
            self.scroll = index + 1 - self.slots;
        }
    }
    fn handle_nav_key(&mut self, key: u32, now: f64) -> Option<Action> {
        match key {
            13 => {
                if !self.edit.is_null() {
                    return self.rows.first().filter(|r| r.enabled).map(|r| r.action.clone());
                }
                if let Some(target) = self.hover {
                    return self.action_at(target);
                }
                if let Some(idx) = (0..self.rows.len()).find(|&i| self.rows[i].enabled) {
                    return Some(self.rows[idx].action.clone());
                }
                return self
                    .first_enabled_toolbar()
                    .and_then(|i| self.action_at(PopupTarget::Toolbar(i)));
            }
            37 | 39 => {
                if !self.has_enabled_toolbar() {
                    return None;
                }
                let tb = self.toolbar.as_ref()?;
                let next = match self.hover {
                    Some(PopupTarget::Toolbar(cur)) => {
                        if key == 37 {
                            (0..cur).rev().find(|&i| tb[i].enabled).unwrap_or(cur)
                        } else {
                            (cur + 1..4).find(|&i| tb[i].enabled).unwrap_or(cur)
                        }
                    }
                    _ => {
                        if key == 37 {
                            self.last_enabled_toolbar()?
                        } else {
                            self.first_enabled_toolbar()?
                        }
                    }
                };
                self.hover = Some(PopupTarget::Toolbar(next));
                self.retarget_hover(now);
            }
            40 => {
                let next = match self.hover {
                    Some(PopupTarget::Row(i)) => {
                        (i + 1..self.rows.len()).find(|&j| self.rows[j].enabled)
                    }
                    None | Some(PopupTarget::Toolbar(_)) => {
                        (0..self.rows.len()).find(|&j| self.rows[j].enabled)
                    }
                };
                if let Some(idx) = next {
                    self.hover = Some(PopupTarget::Row(idx));
                    self.scroll_row_into_view(idx);
                    self.retarget_hover(now);
                }
            }
            38 => match self.hover {
                Some(PopupTarget::Row(i)) => {
                    if let Some(prev) = (0..i).rev().find(|&j| self.rows[j].enabled) {
                        self.hover = Some(PopupTarget::Row(prev));
                        self.scroll_row_into_view(prev);
                        self.retarget_hover(now);
                    } else if let Some(tb) = self.first_enabled_toolbar() {
                        self.hover = Some(PopupTarget::Toolbar(tb));
                        self.retarget_hover(now);
                    }
                }
                None => {
                    if let Some(tb) = self.first_enabled_toolbar() {
                        self.hover = Some(PopupTarget::Toolbar(tb));
                        self.retarget_hover(now);
                    } else if let Some(last) = (0..self.rows.len()).rev().find(|&j| self.rows[j].enabled) {
                        self.hover = Some(PopupTarget::Row(last));
                        self.scroll_row_into_view(last);
                        self.retarget_hover(now);
                    }
                }
                Some(PopupTarget::Toolbar(_)) => {}
            },
            _ => {}
        }
        None
    }
    fn retarget_hover(&mut self, now: f64) {
        const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.];
        for (i, tween) in self.toolbar_tweens.iter_mut().enumerate() {
            let active = self.hover == Some(PopupTarget::Toolbar(i))
                || self.pressed == Some(PopupTarget::Toolbar(i));
            tween.target(if active { 1. } else { 0. }, now, 180., EASE);
        }
        for (i, tween) in self.hover_tweens.iter_mut().enumerate() {
            let active = self.hover == Some(PopupTarget::Row(i))
                || self.pressed == Some(PopupTarget::Row(i));
            tween.target(if active { 1. } else { 0. }, now, 180., EASE);
        }
    }
    fn toolbar_hover(&self, index: usize, now: f64) -> f32 {
        self.toolbar_tweens.get(index).map_or(0., |t| t.sample(now))
    }
    fn row_hover(&self, index: usize, now: f64) -> f32 {
        self.hover_tweens.get(index).map_or(0., |t| t.sample(now))
    }
    pub(super) fn moving(&self, now: f64) -> bool {
        self.open_alpha.moving(now)
            || self.open_scale.moving(now)
            || self.toolbar_tweens.iter().any(|t| t.moving(now))
            || self.hover_tweens.iter().any(|t| t.moving(now))
    }
}

fn build_items_popup_model(
    items: &[Item],
    ids: &[String],
) -> Option<(String, String, [ToolbarButton; 4], Vec<Row>)> {
    let mut targets: Vec<&Item> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for id in ids {
        if let Some(item) = items.iter().find(|i| i.id == *id) {
            if seen.insert(item.id.as_str()) {
                targets.push(item);
            }
        }
    }
    if targets.is_empty() {
        return None;
    }
    let multi = targets.len() > 1;
    let pinned_targets: Vec<&Item> = targets.iter().copied().filter(|i| !i.catalog).collect();
    let local_targets: Vec<&Item> = targets
        .iter()
        .copied()
        .filter(|i| shell_ops::is_local_file_item(i))
        .collect();
    let catalog_targets: Vec<&Item> = targets.iter().copied().filter(|i| i.catalog).collect();

    let (title, subtitle) = if !multi {
        let item = targets[0];
        let sub = match item.kind.as_str() {
            "aumid" => "MICROSOFT STORE APP",
            "folder" => "FOLDER",
            "shell" => "WINDOWS LOCATION",
            _ => "PINNED ITEM",
        };
        (item.name.clone(), sub.to_owned())
    } else {
        (
            format!("{} items selected", targets.len()),
            "MULTIPLE ITEMS".to_owned(),
        )
    };

    let all_ids: Vec<String> = targets.iter().map(|i| i.id.clone()).collect();
    let has_local = !local_targets.is_empty();
    let toolbar = if !multi {
        let id = all_ids[0].clone();
        let can_rename = !targets[0].catalog;
        [
            ToolbarButton {
                label: "Cut",
                action: Action::Cut(id.clone()),
                icon: ToolbarIcon::Cut,
                enabled: has_local,
            },
            ToolbarButton {
                label: "Copy",
                action: Action::Copy(id.clone()),
                icon: ToolbarIcon::Copy,
                enabled: has_local,
            },
            ToolbarButton {
                label: "Rename",
                action: Action::Rename(id.clone()),
                icon: ToolbarIcon::Rename,
                enabled: can_rename,
            },
            ToolbarButton {
                label: "Delete",
                action: Action::Delete(id),
                icon: ToolbarIcon::Delete,
                enabled: has_local,
            },
        ]
    } else {
        [
            ToolbarButton {
                label: "Cut",
                action: Action::CutMany(all_ids.clone()),
                icon: ToolbarIcon::Cut,
                enabled: has_local,
            },
            ToolbarButton {
                label: "Copy",
                action: Action::CopyMany(all_ids.clone()),
                icon: ToolbarIcon::Copy,
                enabled: has_local,
            },
            ToolbarButton {
                label: "Rename",
                action: Action::Rename(all_ids[0].clone()),
                icon: ToolbarIcon::Rename,
                enabled: false,
            },
            ToolbarButton {
                label: "Delete",
                action: Action::DeleteMany(all_ids.clone()),
                icon: ToolbarIcon::Delete,
                enabled: has_local,
            },
        ]
    };

    let mut rows = Vec::new();
    let mut push = |label: &str, action: Action, icon: u8, enabled: bool, danger: bool| {
        rows.push(Row {
            label: label.into(),
            action,
            icon,
            enabled,
            danger,
        });
    };

    if !multi {
        let item = targets[0];
        let id = &all_ids[0];
        push("Open", Action::Open(id.clone()), 1, true, false);
        push(
            "Open file location",
            Action::Reveal(id.clone()),
            7,
            has_local,
            false,
        );
        if item.target.eq_ignore_ascii_case("shell:RecycleBinFolder") {
            push(
                "Empty Recycle Bin",
                Action::EmptyRecycleBin(id.clone()),
                5,
                true,
                true,
            );
        }
        if item.catalog {
            push("Pin to dock", Action::Pin(id.clone()), 0, true, false);
            push(
                "Properties",
                Action::Properties(id.clone()),
                8,
                shell_ops::supports_properties(item),
                false,
            );
        }
        if !item.catalog {
            push("Change icon...", Action::Icon(id.clone()), 3, true, false);
            if item.has_custom_icon() {
                push("Reset icon", Action::ResetIcon(id.clone()), 3, true, false);
            }
            let pinned_count = items.iter().filter(|i| !i.catalog).count();
            push(
                "Group with...",
                Action::Groups(id.clone()),
                0,
                pinned_count > 1,
                false,
            );
            push(
                "Ungroup",
                Action::Ungroup(id.clone()),
                0,
                item.group.is_some(),
                false,
            );
            push(
                "Properties",
                Action::Properties(id.clone()),
                8,
                shell_ops::supports_properties(item),
                false,
            );
            push(
                "Remove from Lumen",
                Action::Remove(id.clone()),
                5,
                true,
                true,
            );
        }
    } else {
        push("Open", Action::OpenMany(all_ids), 1, true, false);
        if !catalog_targets.is_empty() {
            let catalog_ids = catalog_targets.iter().map(|i| i.id.clone()).collect();
            push("Pin to dock", Action::PinMany(catalog_ids), 0, true, false);
        }
        let pinned_ids: Vec<String> = pinned_targets.iter().map(|i| i.id.clone()).collect();
        let all_same_group = pinned_targets.len() >= 2
            && pinned_targets[0].group.is_some()
            && pinned_targets
                .iter()
                .all(|i| i.group == pinned_targets[0].group);
        let can_group = pinned_targets.len() >= 2 && !all_same_group;
        push(
            "Group",
            Action::GroupMany(pinned_ids.clone()),
            0,
            can_group,
            false,
        );
        let can_ungroup = pinned_targets.iter().any(|i| i.group.is_some());
        push(
            "Ungroup",
            Action::UngroupMany(pinned_ids.clone()),
            0,
            can_ungroup,
            false,
        );
        if !pinned_ids.is_empty() {
            push(
                "Remove from Lumen",
                Action::RemoveMany(pinned_ids),
                5,
                true,
                true,
            );
        }
    }

    Some((title, subtitle, toolbar, rows))
}

fn build_recycle_bin_icons_popup_model(
    items: &[Item],
    id: &str,
) -> Option<(String, String, Vec<Row>)> {
    let item = items.iter().find(|i| i.id == id)?;
    let mut rows = vec![
        Row {
            label: "Empty icon...".into(),
            action: Action::IconEmpty(id.to_owned()),
            icon: 3,
            enabled: true,
            danger: false,
        },
        Row {
            label: "Full icon...".into(),
            action: Action::IconFull(id.to_owned()),
            icon: 3,
            enabled: true,
            danger: false,
        },
    ];
    if item.has_custom_empty_icon() {
        rows.push(Row {
            label: "Reset Empty icon".into(),
            action: Action::ResetIconEmpty(id.to_owned()),
            icon: 3,
            enabled: true,
            danger: false,
        });
    }
    if item.has_custom_full_icon() {
        rows.push(Row {
            label: "Reset Full icon".into(),
            action: Action::ResetIconFull(id.to_owned()),
            icon: 3,
            enabled: true,
            danger: false,
        });
    }
    Some((
        "Change icon".into(),
        "RECYCLE BIN · EMPTY & FULL".into(),
        rows,
    ))
}

static CUSTOM_ICON_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_custom_icon_filename() -> String {
    let seq = CUSTOM_ICON_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(
        "native-custom-{}-{}-{seq}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

fn migrate_legacy_custom_icon(item: &mut Item) -> Option<String> {
    if item.icon_empty.is_none() && item.icon_full.is_none() {
        if let Some(legacy) = item.icon.as_deref().filter(|n| n.starts_with("native-custom-")) {
            return Some(legacy.to_owned());
        }
    }
    None
}

fn apply_recycle_bin_icon_file(item: &mut Item, full: bool, file: String) {
    let legacy = migrate_legacy_custom_icon(item);
    item.icon = None;
    if full {
        if let Some(old) = legacy {
            item.icon_empty = Some(old);
        }
        item.icon_full = Some(file);
    } else {
        if let Some(old) = legacy {
            item.icon_full = Some(old);
        }
        item.icon_empty = Some(file);
    }
}

fn reset_recycle_bin_icon_state(item: &mut Item, full: bool) {
    let legacy = migrate_legacy_custom_icon(item);
    if full {
        if let Some(old) = legacy {
            item.icon_empty = Some(old);
            item.icon = None;
        }
        item.icon_full = None;
    } else {
        if let Some(old) = legacy {
            item.icon_full = Some(old);
            item.icon = None;
        }
        item.icon_empty = None;
    }
}

fn reset_all_icons_state(item: &mut Item) {
    item.icon = None;
    item.icon_empty = None;
    item.icon_full = None;
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    parent: usize,
) -> LRESULT {
    if message == WM_KEYDOWN && (wparam == 13 || wparam == 27) {
        PostMessageW(parent as HWND, POPUP_KEY, wparam, 0);
        return 0;
    }
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if matches!(
        message,
        WM_CHAR | WM_KEYUP | WM_LBUTTONUP | WM_MOUSEMOVE | WM_SETFOCUS | WM_KILLFOCUS
    ) {
        PostMessageW(parent as HWND, WIDGET_REDRAW, 0, 0);
    }
    result
}

impl App {
    pub(super) unsafe fn sync_desktop_items(&mut self, hwnd: HWND) {
        if self.moving_window || self.tile_drag.is_some() {
            return;
        }
        let changed = if self.dock.sync_desktop {
            let fresh = self.desktop_watch.is_none();
            let watch = self
                .desktop_watch
                .get_or_insert_with(crate::desktop_sync::Watch::new);
            (fresh || watch.changed()) && watch.sync(&mut self.dock)
        } else {
            self.desktop_watch = None;
            let count = self.dock.items.len();
            self.dock.items.retain(|i| !i.id.starts_with("desktop-sync:"));
            count != self.dock.items.len()
        };
        if changed {
            self.dock.apply_sort();
            self.search_cache.get_mut().take();
            let ids: std::collections::HashSet<_> =
                self.dock.items.iter().map(|i| i.id.clone()).collect();
            self.icons.retain(|id, _| ids.contains(id));
            self.scaled_icons.retain(|id, _| ids.contains(id));
            self.tile_cache.retain(|id, _| ids.contains(id));
            self.icon_shadows.retain(|id, _| ids.contains(id));
            self.labels.retain(|id, _| ids.contains(id));
            self.label_shadows.retain(|id, _| ids.contains(id));
            self.zoomed_icons.retain(|(id, _), _| ids.contains(id));
            self.zoomed_icons_2x.retain(|(id, _), _| ids.contains(id));
            self.zoomed_labels.retain(|(id, _), _| ids.contains(id));
            self.prune_selection();
            self.hover = None;
            self.popup = None;
            self.save();
            self.arm_motion(hwnd);
        }
    }
    pub(super) unsafe fn open_popup(&mut self, hwnd: HWND, kind: Kind, anchor: [f32; 2]) {
        self.popup = None;
        self.cancel_pointer(hwnd);
        SetFocus(hwnd);
        let mut toolbar = None;
        let mut rows = Vec::new();
        let (title, subtitle) = match &kind {
            Kind::Add => {
                rows.push(Row {
                    label: "Browse files & apps...".into(),
                    action: Action::Files,
                    icon: 0,
                    enabled: true,
                    danger: false,
                });
                rows.push(Row {
                    label: "Browse folder...".into(),
                    action: Action::Folder,
                    icon: 0,
                    enabled: true,
                    danger: false,
                });
                rows.push(Row {
                    label: "Recycle Bin".into(),
                    action: Action::System(false),
                    icon: 5,
                    enabled: true,
                    danger: false,
                });
                rows.push(Row {
                    label: "This PC".into(),
                    action: Action::System(true),
                    icon: 6,
                    enabled: true,
                    danger: false,
                });
                ("Add anything".into(), "FILES · SHORTCUTS · PLACES".into())
            }
            Kind::Items(ids) => {
                let Some((t, s, tb, r)) = build_items_popup_model(&self.dock.items, ids) else {
                    return;
                };
                toolbar = Some(tb);
                rows = r;
                (t, s)
            }
            Kind::Rename(id) => {
                rows.push(Row {
                    label: "Save name".into(),
                    action: Action::Save(id.clone()),
                    icon: 2,
                    enabled: true,
                    danger: false,
                });
                ("Rename".into(), "NAME IN YOUR DOCK".into())
            }
            Kind::RecycleBinIcons(id) => {
                let Some((t, s, r)) = build_recycle_bin_icons_popup_model(&self.dock.items, id)
                else {
                    return;
                };
                rows = r;
                (t, s)
            }
        };
        let (w, h) = self.dimensions(hwnd);
        let width = match &kind {
            Kind::Items(_) => 264_f32.min(w as f32 - 24.).max(148.),
            Kind::Add | Kind::Rename(_) | Kind::RecycleBinIcons(_) => {
                244_f32.min(w as f32 - 32.).max(148.)
            }
        };
        let list_offset = if matches!(kind, Kind::Rename(_)) {
            110.
        } else if toolbar.is_some() {
            104.
        } else {
            60.
        };
        let slots = rows
            .len()
            .min((((h as f32 - list_offset - 24.) / 32.).floor().max(1.)) as usize);
        let height = if matches!(kind, Kind::Rename(_)) {
            152.
        } else if toolbar.is_some() {
            104. + slots as f32 * 32. + 8.
        } else {
            70. + slots as f32 * 32.
        };
        let x = anchor[0].clamp(16., (w as f32 - width - 16.).max(16.));
        let y = (anchor[1] - height - 8.).clamp(16., (h as f32 - height - 16.).max(16.));
        let hover_tweens = vec![crate::motion::Tween::fixed(0.); rows.len()];
        let now = self.now();
        let mut open_alpha = crate::motion::Tween::fixed(0.);
        let mut open_scale = crate::motion::Tween::fixed(0.95);
        open_alpha.target(1., now, 160., [0.2, 0.9, 0.2, 1.]);
        open_scale.target(1., now, 160., [0.2, 0.9, 0.2, 1.]);
        let mut popup = Popup {
            rect: [x, y, x + width, y + height],
            kind: kind.clone(),
            title,
            subtitle,
            toolbar,
            toolbar_tweens: [crate::motion::Tween::fixed(0.); 4],
            rows,
            hover: None,
            pressed: None,
            hover_tweens,
            open_alpha,
            open_scale,
            scroll: 0,
            slots,
            edit: null_mut(),
            brush: null_mut(),
        };
        if let Kind::Rename(id) = &kind {
            let name = self
                .dock
                .items
                .iter()
                .find(|i| i.id == *id)
                .map_or("", |i| i.name.as_str());
            popup.brush = CreateSolidBrush(rgb(30, 32, 36));
            popup.edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide(name).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                self.px(x as i32 + 14),
                self.px(y as i32 + 65),
                self.px(width as i32 - 28),
                self.px(28),
                hwnd,
                EDIT_ID as _,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(popup.edit, WM_SETFONT, self.search_font as usize, 1);
            SendMessageW(popup.edit, EM_LIMITTEXT, 128, 0);
            SetWindowSubclass(popup.edit, Some(edit_proc), EDIT_ID, hwnd as usize);
            popup.slots = 1;
        }
        let edit = popup.edit;
        self.popup = Some(popup);
        if !edit.is_null() {
            SetFocus(edit);
            SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_SETSEL, 0, -1);
        }
        self.arm_motion(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
    pub(super) unsafe fn close_popup(&mut self, hwnd: HWND) -> bool {
        if self.popup.take().is_some() {
            self.arm_motion(hwnd);
            InvalidateRect(hwnd, null(), 0);
            true
        } else {
            false
        }
    }
    pub(super) unsafe fn popup_down(&mut self, hwnd: HWND, p: [f32; 2]) -> bool {
        let now = self.now();
        if self.popup.as_ref().is_some_and(|popup| !popup.inside(p)) {
            self.close_popup(hwnd);
            return true;
        }
        let Some(popup) = &mut self.popup else {
            return false;
        };
        if !popup.edit.is_null() {
            if p[1] >= popup.rect[1] + 110. {
                popup.pressed = Some(PopupTarget::Row(0));
                SetCapture(hwnd);
            }
        } else {
            popup.pressed = popup.hit(p);
            SetCapture(hwnd);
        }
        popup.retarget_hover(now);
        self.arm_motion(hwnd);
        true
    }
    pub(super) unsafe fn popup_up(&mut self, hwnd: HWND, p: [f32; 2]) -> bool {
        let now = self.now();
        let Some(popup) = &mut self.popup else {
            return false;
        };
        let pressed = popup.pressed.take();
        let over = if !popup.edit.is_null() && p[1] >= popup.rect[1] + 110. && popup.inside(p) {
            Some(PopupTarget::Row(0))
        } else {
            popup.hit(p)
        };
        popup.retarget_hover(now);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if let (Some(target), Some(over_target)) = (pressed, over) {
            if target == over_target {
                if let Some(action) = popup.action_at(target) {
                    self.popup_action(hwnd, action);
                    return true;
                }
            }
        }
        self.arm_motion(hwnd);
        true
    }
    pub(super) unsafe fn popup_move(&mut self, hwnd: HWND, p: [f32; 2]) -> bool {
        let now = self.now();
        let Some(popup) = &mut self.popup else {
            return false;
        };
        let hover = popup.hit(p);
        if hover != popup.hover {
            popup.hover = hover;
            popup.retarget_hover(now);
            self.arm_motion(hwnd);
        }
        true
    }
    pub(super) unsafe fn popup_leave(&mut self, hwnd: HWND) {
        let now = self.now();
        if let Some(popup) = &mut self.popup {
            if popup.hover.is_some() {
                popup.hover = None;
                popup.retarget_hover(now);
                self.arm_motion(hwnd);
            }
        }
    }
    pub(super) unsafe fn popup_wheel(&mut self, hwnd: HWND, delta: i32) -> bool {
        let now = self.now();
        let Some(popup) = &mut self.popup else {
            return false;
        };
        if delta < 0 {
            popup.scroll = (popup.scroll + 1).min(popup.rows.len().saturating_sub(popup.slots));
        } else {
            popup.scroll = popup.scroll.saturating_sub(1);
        }
        popup.hover = None;
        popup.retarget_hover(now);
        self.arm_motion(hwnd);
        true
    }
    pub(super) unsafe fn popup_key(&mut self, hwnd: HWND, key: u32) -> bool {
        let now = self.now();
        let Some(popup) = &mut self.popup else {
            return false;
        };
        if key == 27 {
            self.close_popup(hwnd);
            SetFocus(hwnd);
            return true;
        }
        let action = popup.handle_nav_key(key, now);
        if let Some(action) = action {
            self.popup_action(hwnd, action);
        } else {
            self.arm_motion(hwnd);
        }
        true
    }
    unsafe fn clipboard_action(&mut self, hwnd: HWND, ids: &[String], mode: shell_ops::ClipboardMode) {
        let mut paths = Vec::new();
        let mut matched_ids = Vec::new();
        let mut first_name: Option<String> = None;
        for id in ids {
            if let Some(item) = self.dock.items.iter().find(|i| i.id == *id) {
                if shell_ops::is_local_file_item(item) {
                    if let Some(clean) = shell_ops::normalize_local_path(&item.target) {
                        paths.push(clean);
                        matched_ids.push(item.id.clone());
                        if first_name.is_none() {
                            first_name = Some(item.name.clone());
                        }
                    }
                }
            }
        }
        if paths.is_empty() {
            return;
        }
        if shell_ops::copy_paths_to_clipboard(hwnd, &paths, mode) {
            match mode {
                shell_ops::ClipboardMode::Cut => {
                    let now = self.now();
                    self.cut_ids = matched_ids.into_iter().collect();
                    self.cut_times.clear();
                    for id in &self.cut_ids {
                        self.cut_times.insert(id.clone(), now);
                    }
                    SetTimer(hwnd, CUT_FADE_TIMER, CUT_HOLD_MS as u32, None);
                    self.status = if paths.len() == 1 {
                        format!("Cut {}", first_name.unwrap_or_default())
                    } else {
                        format!("Cut {} items", paths.len())
                    };
                }
                shell_ops::ClipboardMode::Copy => {
                    self.cut_ids.clear();
                    self.cut_times.clear();
                    KillTimer(hwnd, CUT_FADE_TIMER);
                    self.status = if paths.len() == 1 {
                        format!("Copied {}", first_name.unwrap_or_default())
                    } else {
                        format!("Copied {} items", paths.len())
                    };
                }
            }
            self.status_ticks = 0;
            InvalidateRect(hwnd, null(), 0);
        }
    }
    fn reconcile_deleted_targets(
        &mut self,
        targets: &[(String, String, String, String)],
    ) -> usize {
        let mut deleted_ids: HashSet<String> = HashSet::new();
        let mut deleted_targets: Vec<String> = Vec::new();
        let mut first_name: Option<String> = None;
        for (id, name, raw_target, clean_path) in targets {
            if std::fs::symlink_metadata(clean_path).is_err() {
                deleted_ids.insert(id.clone());
                deleted_targets.push(raw_target.clone());
                deleted_targets.push(clean_path.clone());
                if first_name.is_none() {
                    first_name = Some(name.clone());
                }
            }
        }
        if deleted_ids.is_empty() {
            return 0;
        }
        let count = deleted_ids.len();
        self.dock.remove_selection(&deleted_ids);
        // `remove_selection` skips `catalog` items, so purge deleted catalog entries explicitly.
        self.dock.items.retain(|i| !deleted_ids.contains(&i.id));
        self.dock.hidden_desktop_targets.retain(|t| {
            !deleted_targets.iter().any(|d| d.eq_ignore_ascii_case(t))
        });
        self.dock.apply_sort();
        self.bump_dock_revision();
        for id in &deleted_ids {
            self.invalidate_item_caches(id);
        }
        self.prune_selection();
        self.selected = 0;
        self.save();
        self.status = if count == 1 {
            format!("Deleted {}", first_name.unwrap_or_default())
        } else {
            format!("Deleted {count} items")
        };
        self.status_ticks = 0;
        count
    }
    unsafe fn delete_action(&mut self, hwnd: HWND, ids: &[String]) {
        let mut targets: Vec<(String, String, String, String)> = Vec::new();
        for id in ids {
            if let Some(item) = self.dock.items.iter().find(|i| i.id == *id) {
                if shell_ops::is_local_file_item(item) {
                    if let Some(clean) = shell_ops::normalize_local_path(&item.target) {
                        targets.push((
                            item.id.clone(),
                            item.name.clone(),
                            item.target.clone(),
                            clean,
                        ));
                    }
                }
            }
        }
        if targets.is_empty() {
            return;
        }
        let permanent = GetKeyState(VK_SHIFT as i32) < 0;
        let paths: Vec<String> = targets.iter().map(|(_, _, _, clean)| clean.clone()).collect();
        let res = shell_ops::delete_paths_via_shell(hwnd, &paths, permanent);
        let deleted_count = self.reconcile_deleted_targets(&targets);
        if let Err(code) = res {
            self.status = if deleted_count > 0 {
                format!("Delete failed ({code}); removed {deleted_count} deleted item(s)")
            } else {
                format!("Delete failed ({code})")
            };
            self.status_ticks = 0;
        }
        self.sync_recycle_bin_state(hwnd);
    }
    pub(super) unsafe fn popup_action(&mut self, hwnd: HWND, action: Action) {
        let anchor = self
            .popup
            .as_ref()
            .map_or([30., 180.], |p| [p.rect[0], p.rect[3] + 8.]);
        let rename = self.popup.as_ref().filter(|p| !p.edit.is_null()).map(|p| {
            let len = GetWindowTextLengthW(p.edit).clamp(0, 128) as usize;
            let mut text = vec![0u16; len + 1];
            GetWindowTextW(p.edit, text.as_mut_ptr(), text.len() as i32);
            String::from_utf16_lossy(&text[..len]).trim().to_owned()
        });
        self.popup = None;
        match action {
            Action::Pin(id) => {
                if let Some(item) = self.dock.items.iter_mut().find(|i| i.id == id) {
                    item.catalog = false;
                    let target = item.target.clone();
                    self.dock
                        .hidden_desktop_targets
                        .retain(|t| !t.eq_ignore_ascii_case(&target));
                }
                self.dock.apply_sort();
                self.save();
            }
            Action::PinMany(ids) => {
                let set: HashSet<String> = ids.into_iter().collect();
                let mut unhide_targets = Vec::new();
                for item in &mut self.dock.items {
                    if set.contains(&item.id) {
                        item.catalog = false;
                        unhide_targets.push(item.target.clone());
                    }
                }
                self.dock.hidden_desktop_targets.retain(|t| {
                    !unhide_targets.iter().any(|u| u.eq_ignore_ascii_case(t))
                });
                self.dock.apply_sort();
                self.save();
            }
            Action::Files => self.add_files(hwnd),
            Action::Folder => self.add_folder(hwnd),
            Action::System(pc) => {
                self.context_command(hwnd, if pc { CMD_PC } else { CMD_BIN }, None)
            }
            Action::Open(id) => {
                if let Some(i) = self.dock.items.iter().position(|i| i.id == id) {
                    self.launch(hwnd, i);
                }
            }
            Action::OpenMany(ids) => {
                self.open_many(hwnd, &ids);
            }
            Action::Cut(id) => {
                self.clipboard_action(hwnd, &[id], shell_ops::ClipboardMode::Cut);
            }
            Action::CutMany(ids) => {
                self.clipboard_action(hwnd, &ids, shell_ops::ClipboardMode::Cut);
            }
            Action::Copy(id) => {
                self.clipboard_action(hwnd, &[id], shell_ops::ClipboardMode::Copy);
            }
            Action::CopyMany(ids) => {
                self.clipboard_action(hwnd, &ids, shell_ops::ClipboardMode::Copy);
            }
            Action::Delete(id) => {
                self.delete_action(hwnd, &[id]);
            }
            Action::DeleteMany(ids) => {
                self.delete_action(hwnd, &ids);
            }
            Action::Reveal(id) => {
                if let Some(item) = self.dock.items.iter().find(|i| i.id == id) {
                    if shell_ops::reveal_item_location(hwnd, &item.target).is_err() {
                        self.status = "This item has no local file to reveal".into();
                        self.status_ticks = 0;
                    }
                }
            }
            Action::Properties(id) => {
                if let Some(item) = self.dock.items.iter().find(|i| i.id == id) {
                    if shell_ops::open_item_properties(hwnd, item).is_err() {
                        self.status = "Could not open properties".into();
                        self.status_ticks = 0;
                    }
                }
            }
            Action::EmptyRecycleBin(id) => {
                let res = SHEmptyRecycleBinW(hwnd, null(), 0);
                if res == S_OK {
                    self.invalidate_item_caches(&id);
                    self.status = "Emptied Recycle Bin".into();
                    self.status_ticks = 0;
                    InvalidateRect(hwnd, null(), 0);
                }
                self.sync_recycle_bin_state(hwnd);
            }
            Action::Rename(id) => self.open_popup(hwnd, Kind::Rename(id), anchor),
            Action::Groups(id) => self.begin_group_selection(hwnd, &id),
            Action::GroupMany(ids) => {
                let set: HashSet<String> = ids.into_iter().collect();
                if self.dock.group_selection(&set) {
                    self.dock.apply_sort();
                    self.multi_selected.clear();
                    self.save();
                }
            }
            Action::Icon(id) => {
                if self
                    .dock
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .is_some_and(|i| i.is_recycle_bin())
                {
                    self.open_popup(hwnd, Kind::RecycleBinIcons(id), anchor);
                } else {
                    self.change_icon(hwnd, &id);
                }
            }
            Action::IconEmpty(id) => self.change_recycle_bin_icon(hwnd, &id, false),
            Action::IconFull(id) => self.change_recycle_bin_icon(hwnd, &id, true),
            Action::ResetIconEmpty(id) => self.reset_recycle_bin_icon(hwnd, &id, false),
            Action::ResetIconFull(id) => self.reset_recycle_bin_icon(hwnd, &id, true),
            Action::ResetIcon(id) => {
                if let Some(item) = self.dock.items.iter_mut().find(|i| i.id == id) {
                    reset_all_icons_state(item);
                }
                self.invalidate_item_caches(&id);
                self.save();
            }
            Action::Remove(id) => {
                let set: HashSet<String> = [id.clone()].into_iter().collect();
                if self.dock.remove_selection(&set) > 0 {
                    self.invalidate_item_caches(&id);
                    self.prune_selection();
                    self.selected = 0;
                    self.save();
                }
            }
            Action::RemoveMany(ids) => {
                let set: HashSet<String> = ids.iter().cloned().collect();
                if self.dock.remove_selection(&set) > 0 {
                    for id in &ids {
                        self.invalidate_item_caches(id);
                    }
                    self.prune_selection();
                    self.selected = 0;
                    self.save();
                }
            }
            Action::Ungroup(id) => {
                self.dock.ungroup(&id);
                self.dock.apply_sort();
                self.save();
            }
            Action::UngroupMany(ids) => {
                let set: HashSet<String> = ids.into_iter().collect();
                if self.dock.ungroup_selection(&set) {
                    self.dock.apply_sort();
                    self.multi_selected.clear();
                    self.save();
                }
            }
            Action::Save(id) => {
                if let Some(name) = rename.filter(|s| !s.is_empty()) {
                    if let Some(item) = self.dock.items.iter_mut().find(|i| i.id == id) {
                        item.name = name;
                        self.invalidate_item_caches(&id);
                        self.dock.apply_sort();
                        self.save();
                    }
                }
                SetFocus(hwnd);
            }
        }
        self.arm_motion(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn pick_and_save_custom_icon(
        &mut self,
        hwnd: HWND,
        dialog_title: &str,
    ) -> Option<Result<String, String>> {
        let mut buffer = vec![0u16; 32768];
        let filter = wide("Images and icons\0*.png;*.jpg;*.jpeg;*.bmp;*.ico\0\0");
        let title = wide(dialog_title);
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = hwnd;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = buffer.as_mut_ptr();
        dialog.nMaxFile = buffer.len() as u32;
        dialog.lpstrTitle = title.as_ptr();
        dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut dialog) == 0 {
            return None;
        }
        let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        let path = String::from_utf16_lossy(&buffer[..len]);
        Some((|| -> Result<String, String> {
            let reader = image::ImageReader::open(&path).map_err(|e| e.to_string())?;
            let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
            if w > 4096 || h > 4096 {
                return Err("Choose an image up to 4096 pixels per side".into());
            }
            let image = image::open(&path).map_err(|e| e.to_string())?;
            let dir = self.root.join("config/icons");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let file = next_custom_icon_filename();
            image.save(dir.join(&file)).map_err(|e| e.to_string())?;
            Ok(file)
        })())
    }
    unsafe fn change_icon(&mut self, hwnd: HWND, id: &str) {
        let Some(result) = self.pick_and_save_custom_icon(hwnd, "Choose an icon image") else {
            return;
        };
        match result {
            Ok(file) => {
                if let Some(item) = self.dock.items.iter_mut().find(|i| i.id == id) {
                    item.icon = Some(file);
                }
                self.invalidate_item_caches(id);
                self.save();
            }
            Err(error) => {
                self.status = error;
                self.status_ticks = 0;
            }
        }
    }
    unsafe fn change_recycle_bin_icon(&mut self, hwnd: HWND, id: &str, full: bool) {
        let title = if full {
            "Choose a Full Recycle Bin icon"
        } else {
            "Choose an Empty Recycle Bin icon"
        };
        let Some(result) = self.pick_and_save_custom_icon(hwnd, title) else {
            return;
        };
        match result {
            Ok(file) => {
                if let Some(item) = self.dock.items.iter_mut().find(|i| i.id == id) {
                    apply_recycle_bin_icon_file(item, full, file);
                }
                self.sync_recycle_bin_state(hwnd);
                self.invalidate_item_caches(id);
                self.save();
            }
            Err(error) => {
                self.status = error;
                self.status_ticks = 0;
            }
        }
    }
    unsafe fn reset_recycle_bin_icon(&mut self, hwnd: HWND, id: &str, full: bool) {
        if let Some(item) = self.dock.items.iter_mut().find(|i| i.id == id) {
            reset_recycle_bin_icon_state(item, full);
        }
        self.sync_recycle_bin_state(hwnd);
        self.invalidate_item_caches(id);
        self.save();
    }
    pub(super) unsafe fn paint_popup(&mut self, dc: HDC, _hwnd: HWND) {
        let Some(popup) = &self.popup else {
            return;
        };
        let now = self.paint_time;
        let open_a = popup.open_alpha.sample(now).clamp(0., 1.);
        if open_a <= 0.001 {
            return;
        }
        let open_s = popup.open_scale.sample(now);
        let raw = popup.rect;
        let cx = (raw[0] + raw[2]) * 0.5;
        let cy = (raw[1] + raw[3]) * 0.5;
        let hw = (raw[2] - raw[0]) * 0.5 * open_s;
        let hh = (raw[3] - raw[1]) * 0.5 * open_s;
        let r = [cx - hw, cy - hh, cx + hw, cy + hh];
        let canvas = Canvas::new(dc, self.dpi);
        canvas.soft_shadow(r, 18., 64. * open_a, 10., 4.);
        canvas.round(
            r,
            18.,
            rgb(30, 32, 36),
            (255. * open_a).round() as u8,
            false,
            false,
        );
        canvas.round(r, 18., 0xffffff, (22. * open_a).round() as u8, true, false);
        let text = rgb(241, 242, 248);
        let muted = rgb(172, 188, 199);
        canvas.text(
            &popup.title,
            [r[0] + 16., r[1] + 10., r[2] - 16., r[1] + 31.],
            12.,
            true,
            text,
            0,
        );
        canvas.text(
            &popup.subtitle,
            [r[0] + 16., r[1] + 30., r[2] - 16., r[1] + 44.],
            8.5,
            true,
            muted,
            0,
        );
        if let Some(tb) = &popup.toolbar {
            let btn_w = ((r[2] - r[0]) - 16. - 12.) / 4.;
            let by0 = r[1] + 48.;
            let by1 = r[1] + 94.;
            for (i, btn) in tb.iter().enumerate() {
                let bx0 = r[0] + 8. + i as f32 * (btn_w + 4.);
                let bx1 = bx0 + btn_w;
                let br = [bx0, by0, bx1, by1];
                let hover = popup.toolbar_hover(i, now);
                if btn.enabled && hover > 0.001 {
                    let alpha = (hover
                        * if popup.pressed == Some(PopupTarget::Toolbar(i)) {
                            28.
                        } else {
                            18.
                        })
                    .round() as u8;
                    if alpha > 0 {
                        canvas.round(br, 9., text, alpha, false, false);
                    }
                }
                let col = if btn.enabled { text } else { muted };
                let alpha = if btn.enabled { 235 } else { 105 };
                let ix = (bx0 + bx1) * 0.5 - 7.5;
                let iy = by0 + 7.;
                match btn.icon {
                    ToolbarIcon::Cut => {
                        canvas.round(
                            [ix + 1.5, iy + 9., ix + 5.5, iy + 13.],
                            2.,
                            col,
                            alpha,
                            true,
                            false,
                        );
                        canvas.round(
                            [ix + 9.5, iy + 9., ix + 13.5, iy + 13.],
                            2.,
                            col,
                            alpha,
                            true,
                            false,
                        );
                        canvas.line(
                            &[(ix + 4.5, iy + 9.5), (ix + 11.5, iy + 1.5)],
                            col,
                            alpha,
                            1.2,
                        );
                        canvas.line(
                            &[(ix + 10.5, iy + 9.5), (ix + 3.5, iy + 1.5)],
                            col,
                            alpha,
                            1.2,
                        );
                    }
                    ToolbarIcon::Copy => {
                        canvas.round(
                            [ix + 4.5, iy + 1., ix + 13.5, iy + 10.],
                            2.,
                            col,
                            alpha,
                            true,
                            false,
                        );
                        canvas.round(
                            [ix + 1.5, iy + 4., ix + 10.5, iy + 13.],
                            2.,
                            col,
                            alpha,
                            true,
                            false,
                        );
                    }
                    ToolbarIcon::Rename => {
                        canvas.line(
                            &[
                                (ix + 2., iy + 13.),
                                (ix + 5., iy + 13.),
                                (ix + 13., iy + 5.),
                                (ix + 10., iy + 2.),
                                (ix + 2., iy + 10.),
                                (ix + 2., iy + 13.),
                            ],
                            col,
                            alpha,
                            1.2,
                        );
                    }
                    ToolbarIcon::Delete => {
                        canvas.line(
                            &[(ix + 2.5, iy + 3.5), (ix + 12.5, iy + 3.5)],
                            col,
                            alpha,
                            1.2,
                        );
                        canvas.line(
                            &[
                                (ix + 5.5, iy + 3.5),
                                (ix + 5.5, iy + 1.5),
                                (ix + 9.5, iy + 1.5),
                                (ix + 9.5, iy + 3.5),
                            ],
                            col,
                            alpha,
                            1.1,
                        );
                        canvas.line(
                            &[
                                (ix + 3.5, iy + 3.5),
                                (ix + 4.2, iy + 13.5),
                                (ix + 10.8, iy + 13.5),
                                (ix + 11.5, iy + 3.5),
                            ],
                            col,
                            alpha,
                            1.2,
                        );
                    }
                }
                canvas.text_alpha(
                    btn.label,
                    [bx0 + 2., by0 + 25., bx1 - 2., by0 + 42.],
                    9.,
                    false,
                    col,
                    1,
                    alpha,
                );
            }
            canvas.line(
                &[(r[0] + 14., r[1] + 99.), (r[2] - 14., r[1] + 99.)],
                muted,
                40,
                0.7,
            );
        }
        let rename = !popup.edit.is_null();
        let list_top = if popup.toolbar.is_some() { 104. } else { 60. };
        for index in popup.scroll..(popup.scroll + popup.slots).min(popup.rows.len()) {
            let row = &popup.rows[index];
            let y = if rename {
                r[1] + 111.
            } else {
                r[1] + list_top + (index - popup.scroll) as f32 * 32.
            };
            let hover = popup.row_hover(index, now);
            if row.enabled && hover > 0.001 {
                let alpha = (hover
                    * if popup.pressed == Some(PopupTarget::Row(index)) {
                        26.
                    } else {
                        18.
                    })
                .round() as u8;
                if alpha > 0 {
                    canvas.round(
                        [r[0] + 8., y, r[2] - 8., y + 30.],
                        9.,
                        text,
                        alpha,
                        false,
                        false,
                    );
                }
            }
            if row.danger {
                canvas.line(
                    &[(r[0] + 14., y - 3.), (r[2] - 14., y - 3.)],
                    muted,
                    40,
                    0.7,
                );
            }
            let color = if !row.enabled {
                muted
            } else if row.danger {
                rgb(248, 148, 150)
            } else {
                text
            };
            let x = r[0] + 18.;
            let iy = y + 8.;
            match row.icon {
                0 => {
                    canvas.line(
                        &[
                            (x, iy + 3.),
                            (x, iy + 13.),
                            (x + 12., iy + 13.),
                            (x + 12., iy + 3.),
                            (x + 6., iy + 3.),
                            (x + 4., iy),
                            (x, iy),
                            (x, iy + 3.),
                        ],
                        color,
                        180,
                        1.1,
                    );
                }
                1 => canvas.line(
                    &[
                        (x + 2., iy),
                        (x + 2., iy + 13.),
                        (x + 12., iy + 6.5),
                        (x + 2., iy),
                    ],
                    color,
                    200,
                    1.1,
                ),
                2 => {
                    canvas.line(
                        &[
                            (x, iy + 12.),
                            (x + 3., iy + 12.),
                            (x + 12., iy + 3.),
                            (x + 9., iy),
                            (x, iy + 9.),
                            (x, iy + 12.),
                        ],
                        color,
                        200,
                        1.1,
                    );
                }
                3 => {
                    canvas.round([x, iy, x + 13., iy + 13.], 2., color, 180, true, false);
                    canvas.line(
                        &[
                            (x + 2., iy + 10.),
                            (x + 5., iy + 6.),
                            (x + 8., iy + 9.),
                            (x + 11., iy + 5.),
                        ],
                        color,
                        180,
                        1.,
                    );
                }
                4 => {
                    canvas.round([x + 4., iy, x + 13., iy + 10.], 2., color, 175, true, false);
                    canvas.round([x, iy + 3., x + 9., iy + 13.], 2., color, 200, true, false);
                }
                5 => {
                    canvas.line(
                        &[
                            (x + 1., iy + 3.),
                            (x + 12., iy + 3.),
                            (x + 11., iy + 14.),
                            (x + 3., iy + 14.),
                            (x + 2., iy + 3.),
                            (x, iy + 3.),
                            (x + 13., iy + 3.),
                            (x + 8., iy + 3.),
                            (x + 8., iy),
                            (x + 5., iy),
                            (x + 5., iy + 3.),
                        ],
                        color,
                        190,
                        1.1,
                    );
                }
                7 => {
                    canvas.line(
                        &[
                            (x, iy + 3.),
                            (x, iy + 13.),
                            (x + 12., iy + 13.),
                            (x + 12., iy + 3.),
                            (x + 6., iy + 3.),
                            (x + 4., iy),
                            (x, iy),
                            (x, iy + 3.),
                        ],
                        color,
                        180,
                        1.1,
                    );
                    canvas.line(
                        &[(x + 6., iy + 9.5), (x + 10.5, iy + 5.)],
                        color,
                        200,
                        1.1,
                    );
                    canvas.line(
                        &[(x + 7.5, iy + 5.), (x + 10.5, iy + 5.), (x + 10.5, iy + 8.)],
                        color,
                        200,
                        1.1,
                    );
                }
                8 => {
                    canvas.round([x + 0.5, iy + 0.5, x + 13.5, iy + 13.5], 6.5, color, 185, true, false);
                    canvas.round([x + 6.2, iy + 3.4, x + 7.8, iy + 5.0], 0.8, color, 210, false, false);
                    canvas.line(
                        &[(x + 7., iy + 6.5), (x + 7., iy + 10.5)],
                        color,
                        210,
                        1.4,
                    );
                }
                _ => {
                    canvas.round([x, iy, x + 14., iy + 10.], 2., color, 180, true, false);
                    canvas.line(
                        &[
                            (x + 7., iy + 10.),
                            (x + 7., iy + 14.),
                            (x + 3., iy + 14.),
                            (x + 11., iy + 14.),
                        ],
                        color,
                        190,
                        1.1,
                    );
                }
            }
            canvas.text_medium(
                &row.label,
                [r[0] + 42., y + 5., r[2] - 12., y + 28.],
                11.,
                color,
                0,
            );
        }
        if popup.rows.len() > popup.slots {
            let ratio = popup.scroll as f32 / (popup.rows.len() - popup.slots) as f32;
            let track_h = (r[3] - r[1] - list_top - 12.).max(16.);
            let height = (track_h * popup.slots as f32 / popup.rows.len() as f32)
                .max(16.)
                .min(track_h);
            let y = r[1] + list_top + ratio * (track_h - height);
            canvas.round(
                [r[2] - 6., y, r[2] - 4., y + height],
                1.,
                muted,
                120,
                false,
                false,
            );
        }
        if rename {
            canvas.round(
                [r[0] + 11., r[1] + 60., r[2] - 11., r[1] + 98.],
                9.,
                0,
                40,
                false,
                false,
            );
            drop(canvas);
            let mut rect: RECT = zeroed();
            GetClientRect(popup.edit, &mut rect);
            let edc = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, rect.right, rect.bottom);
            let old = SelectObject(edc, bmp);
            let bg = CreateSolidBrush(rgb(30, 32, 36));
            FillRect(edc, &rect, bg);
            DeleteObject(bg);
            SEARCH_PALETTE.with(|p| p.set(Some((_hwnd, popup.edit, popup.brush, text))));
            SendMessageW(
                popup.edit,
                WM_PRINTCLIENT,
                edc as usize,
                (PRF_CLIENT | PRF_ERASEBKGND) as isize,
            );
            SEARCH_PALETTE.with(|p| p.set(None));
            render::flush(dc);
            BitBlt(
                dc,
                self.px(r[0] as i32 + 14),
                self.px(r[1] as i32 + 65),
                rect.right,
                rect.bottom,
                edc,
                0,
                0,
                SRCCOPY,
            );
            Canvas::new(dc, self.dpi).mark_opaque([
                r[0] + 14.,
                r[1] + 65.,
                r[0] + 14. + rect.right as f32 / self.dpi,
                r[1] + 65. + rect.bottom as f32 / self.dpi,
            ]);
            SelectObject(edc, old);
            DeleteObject(bmp);
            DeleteDC(edc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_item(id: &str, name: &str, target: &str, kind: &str) -> Item {
        Item {
            id: id.into(),
            name: name.into(),
            target: target.into(),
            kind: kind.into(),
            args: None,
            cwd: None,
            icon_source: None,
            icon: None,
            icon_empty: None,
            icon_full: None,
            group: None,
            catalog: false,
        }
    }

    fn test_popup(kind: Kind) -> Popup {
        Popup {
            rect: [10., 20., 274., 320.],
            kind,
            title: String::new(),
            subtitle: String::new(),
            toolbar: None,
            toolbar_tweens: [crate::motion::Tween::fixed(0.); 4],
            rows: Vec::new(),
            hover: None,
            pressed: None,
            hover_tweens: Vec::new(),
            open_alpha: crate::motion::Tween::fixed(1.),
            open_scale: crate::motion::Tween::fixed(1.),
            scroll: 0,
            slots: 0,
            edit: null_mut(),
            brush: null_mut(),
        }
    }

    fn test_items_popup(items: &[Item], ids: &[&str]) -> Popup {
        let id_strings: Vec<String> = ids.iter().map(|s| (*s).to_owned()).collect();
        let (title, subtitle, toolbar, rows) =
            build_items_popup_model(items, &id_strings).expect("popup model should build");
        let slots = rows.len();
        let height = 104. + slots as f32 * 32. + 8.;
        let hover_tweens = vec![crate::motion::Tween::fixed(0.); rows.len()];
        Popup {
            rect: [10., 20., 274., 20. + height],
            kind: Kind::Items(id_strings),
            title,
            subtitle,
            toolbar: Some(toolbar),
            toolbar_tweens: [crate::motion::Tween::fixed(0.); 4],
            rows,
            hover: None,
            pressed: None,
            hover_tweens,
            open_alpha: crate::motion::Tween::fixed(1.),
            open_scale: crate::motion::Tween::fixed(1.),
            scroll: 0,
            slots,
            edit: null_mut(),
            brush: null_mut(),
        }
    }

    #[test]
    fn target_item_id_tracks_items_and_rename_popups() {
        let single = test_popup(Kind::Items(vec!["app-1".into()]));
        assert_eq!(single.target_item_id(), Some("app-1"));
        assert!(single.targets_item("app-1"));
        assert!(!single.targets_item("app-2"));

        let multi = test_popup(Kind::Items(vec!["app-1".into(), "app-2".into()]));
        assert_eq!(multi.target_item_id(), None);
        assert_eq!(multi.target_item_ids(), &["app-1", "app-2"]);
        assert!(multi.targets_item("app-1"));
        assert!(multi.targets_item("app-2"));

        assert_eq!(
            test_popup(Kind::Rename("app-2".into())).target_item_id(),
            Some("app-2")
        );
        assert_eq!(test_popup(Kind::Add).target_item_id(), None);
    }

    #[test]
    fn single_item_popup_builds_top_toolbar_and_rows_with_open_file_location() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let mut local = test_item("app-1", "Local", &manifest, "folder");
        local.icon = Some("native-custom-1.png".into());
        let other = test_item("app-2", "Bin", "shell:RecycleBinFolder", "shell");
        let items = vec![local, other];

        let popup = test_items_popup(&items, &["app-1"]);
        let tb = popup.toolbar.as_ref().unwrap();
        assert_eq!(
            [tb[0].label, tb[1].label, tb[2].label, tb[3].label],
            ["Cut", "Copy", "Rename", "Delete"]
        );
        assert!(tb.iter().all(|b| b.enabled));
        let row_labels: Vec<&str> = popup.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            row_labels,
            vec![
                "Open",
                "Open file location",
                "Change icon...",
                "Reset icon",
                "Group with...",
                "Ungroup",
                "Properties",
                "Remove from Lumen",
            ]
        );
        assert!(popup.rows[1].enabled); // Open file location enabled for local path
        assert!(popup.rows[4].enabled); // Group with... enabled because 2 pinned items
        assert!(!popup.rows[5].enabled); // Ungroup disabled because group is None
        assert!(popup.rows[6].enabled); // Properties enabled for local path
        assert_eq!(popup.rows[6].icon, 8);
        assert!(!popup.rows[6].danger);
        assert_eq!(popup.rows[6].action, Action::Properties("app-1".into()));

        let bin_popup = test_items_popup(&items, &["app-2"]);
        let bin_tb = bin_popup.toolbar.as_ref().unwrap();
        assert!(!bin_tb[0].enabled); // Cut disabled for shell:
        assert!(!bin_tb[1].enabled); // Copy disabled for shell:
        assert!(bin_tb[2].enabled); // Rename enabled for pinned shell:
        assert!(!bin_tb[3].enabled); // Delete disabled for shell:
        let bin_labels: Vec<&str> = bin_popup.rows.iter().map(|r| r.label.as_str()).collect();
        assert!(bin_labels.contains(&"Empty Recycle Bin"));
        let reveal_row = bin_popup
            .rows
            .iter()
            .find(|r| r.label == "Open file location")
            .unwrap();
        assert!(!reveal_row.enabled);
        let prop_idx = bin_labels.iter().position(|&l| l == "Properties").unwrap();
        let remove_idx = bin_labels
            .iter()
            .position(|&l| l == "Remove from Lumen")
            .unwrap();
        assert_eq!(prop_idx + 1, remove_idx);
        assert!(bin_popup.rows[prop_idx].enabled);
    }

    #[test]
    fn multi_item_popup_hides_single_only_rows_disables_rename_and_updates_group_state() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let mut a = test_item("a", "A", &manifest, "folder");
        a.group = Some("g1".into());
        let mut b = test_item("b", "B", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "aumid");
        b.group = Some("g1".into());
        let c = test_item("c", "C", "Microsoft.Notepad_8wekyb3d8bbwe!App", "aumid");

        // All in same group "g1" -> Group disabled, Ungroup enabled.
        let same_group = test_items_popup(&[a.clone(), b.clone(), c.clone()], &["a", "b"]);
        assert_eq!(same_group.title, "2 items selected");
        assert_eq!(same_group.subtitle, "MULTIPLE ITEMS");
        let tb = same_group.toolbar.as_ref().unwrap();
        assert!(tb[0].enabled); // Cut enabled (a is local)
        assert!(tb[1].enabled); // Copy enabled (a is local)
        assert!(!tb[2].enabled); // Rename disabled in multi-selection
        assert!(tb[3].enabled); // Delete enabled (a is local)
        let labels: Vec<&str> = same_group.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Open", "Group", "Ungroup", "Remove from Lumen"]);
        assert!(!same_group.rows[1].enabled); // already in same group
        assert!(same_group.rows[2].enabled); // has group

        // Across group + ungrouped -> Group enabled, Ungroup enabled; all aumid -> toolbar Cut/Copy/Delete disabled.
        let mixed = test_items_popup(&[a, b, c], &["b", "c"]);
        let mixed_tb = mixed.toolbar.as_ref().unwrap();
        assert!(mixed_tb.iter().all(|b| !b.enabled));
        assert!(mixed.rows[1].enabled); // Group enabled
        assert!(mixed.rows[2].enabled); // Ungroup enabled
    }

    #[test]
    fn popup_hit_testing_and_keyboard_navigation_handle_toolbar_and_rows() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let a = test_item("a", "A", &manifest, "folder");
        let b = test_item("b", "B", &manifest, "folder");
        let mut popup = test_items_popup(&[a.clone(), b.clone()], &["a"]);

        // Hit-test each of the 4 toolbar buttons and first row.
        for i in 0..4 {
            let br = popup.toolbar_rect(i).unwrap();
            let center = [(br[0] + br[2]) * 0.5, (br[1] + br[3]) * 0.5];
            assert_eq!(popup.hit(center), Some(PopupTarget::Toolbar(i)));
        }
        assert_eq!(
            popup.hit([popup.rect[0] + 40., popup.rect[1] + 104. + 10.]),
            Some(PopupTarget::Row(0))
        );

        // Keyboard navigation across toolbar and rows.
        assert_eq!(popup.handle_nav_key(39, 10.), None); // Right -> Toolbar(0) Cut
        assert_eq!(popup.hover, Some(PopupTarget::Toolbar(0)));
        assert_eq!(popup.handle_nav_key(39, 20.), None); // Right -> Toolbar(1) Copy
        assert_eq!(popup.hover, Some(PopupTarget::Toolbar(1)));
        assert_eq!(popup.handle_nav_key(40, 30.), None); // Down -> Row(0) Open
        assert_eq!(popup.hover, Some(PopupTarget::Row(0)));
        assert_eq!(popup.handle_nav_key(38, 40.), None); // Up -> Toolbar(0)
        assert_eq!(popup.hover, Some(PopupTarget::Toolbar(0)));
        assert_eq!(popup.handle_nav_key(13, 50.), Some(Action::Cut("a".into())));

        // All-disabled toolbar (multi-selected aumid items): Left/Right is a no-op, Down moves to Open.
        let s1 = test_item("s1", "S1", "Pkg1!App", "aumid");
        let s2 = test_item("s2", "S2", "Pkg2!App", "aumid");
        let mut store_popup = test_items_popup(&[s1, s2], &["s1", "s2"]);
        assert_eq!(store_popup.handle_nav_key(39, 10.), None);
        assert_eq!(store_popup.hover, None);
        assert_eq!(store_popup.handle_nav_key(40, 20.), None);
        assert_eq!(store_popup.hover, Some(PopupTarget::Row(0)));
        assert_eq!(
            store_popup.handle_nav_key(13, 30.),
            Some(Action::OpenMany(vec!["s1".into(), "s2".into()]))
        );
    }

    #[test]
    fn reconcile_deleted_targets_removes_catalog_items_and_handles_partial_deletes() {
        let _ui = crate::native_ui_test_lock();
        let dir = std::env::temp_dir().join(format!(
            "lumen-reconcile-del-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file_a = dir.join("desk_a.txt");
        let file_b = dir.join("keep_b.txt");
        let file_cat = dir.join("cat_c.lnk");
        std::fs::write(&file_b, b"keep").unwrap();
        // file_a and file_cat are absent on disk (simulating deletion while file_b stayed on disk).

        unsafe {
            let test_hwnd = crate::window::hover_zoom_tests::TestHwnd::new(480, 320, 1.0);
            let mut item_a = crate::window::hover_zoom_tests::make_test_item("desktop-sync:a", "DeskA");
            item_a.target = file_a.to_string_lossy().into_owned();
            let mut item_b = crate::window::hover_zoom_tests::make_test_item("pinned-b", "KeepB");
            item_b.target = file_b.to_string_lossy().into_owned();
            let mut item_cat = crate::window::hover_zoom_tests::make_test_item("cat-c", "CatC");
            item_cat.target = file_cat.to_string_lossy().into_owned();
            item_cat.catalog = true;

            let mut app = crate::window::hover_zoom_tests::make_test_app(
                test_hwnd.0,
                1.0,
                false,
                vec![item_a.clone(), item_b.clone(), item_cat.clone()],
            );
            app.dock.hidden_desktop_targets.push(item_a.target.clone());
            app.multi_selected.insert(item_a.id.clone());
            app.multi_selected.insert(item_b.id.clone());
            app.multi_selected.insert(item_cat.id.clone());
            app.cut_ids.insert(item_a.id.clone());
            app.cut_ids.insert(item_b.id.clone());
            app.cut_ids.insert(item_cat.id.clone());

            let targets = vec![
                (item_a.id.clone(), item_a.name.clone(), item_a.target.clone(), item_a.target.clone()),
                (item_b.id.clone(), item_b.name.clone(), item_b.target.clone(), item_b.target.clone()),
                (item_cat.id.clone(), item_cat.name.clone(), item_cat.target.clone(), item_cat.target.clone()),
            ];
            let deleted = app.reconcile_deleted_targets(&targets);
            assert_eq!(deleted, 2);
            assert_eq!(app.dock.items.len(), 1);
            assert_eq!(app.dock.items[0].id, "pinned-b");
            assert!(app.dock.hidden_desktop_targets.is_empty());
            assert_eq!(app.multi_selected.len(), 1);
            assert!(app.multi_selected.contains("pinned-b"));
            assert_eq!(app.cut_ids.len(), 1);
            assert!(app.cut_ids.contains("pinned-b"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_item_popup_handles_mixed_catalog_pinned_and_shell_items() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let pinned_local = test_item("pin-1", "PinnedLocal", &manifest, "folder");
        let mut catalog_local = test_item("cat-1", "CatalogLocal", &manifest, "folder");
        catalog_local.catalog = true;
        let shell_item = test_item("shell-1", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        let items = vec![pinned_local, catalog_local, shell_item];

        // Mixed [pinned_local, catalog_local, shell_item]:
        // 2 pinned items -> Group enabled, RemoveMany targets only pinned, PinMany targets catalog.
        let mixed = test_items_popup(&items, &["pin-1", "cat-1", "shell-1"]);
        let labels: Vec<&str> = mixed.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Open", "Pin to dock", "Group", "Ungroup", "Remove from Lumen"]
        );
        assert_eq!(
            mixed.rows[1].action,
            Action::PinMany(vec!["cat-1".into()])
        );
        assert!(mixed.rows[2].enabled);
        assert_eq!(
            mixed.rows[2].action,
            Action::GroupMany(vec!["pin-1".into(), "shell-1".into()])
        );
        assert!(!mixed.rows[3].enabled);
        assert!(mixed.rows[4].enabled);
        assert_eq!(
            mixed.rows[4].action,
            Action::RemoveMany(vec!["pin-1".into(), "shell-1".into()])
        );

        // Mixed [pinned_local, catalog_local]: only 1 pinned item -> Group disabled, RemoveMany enabled.
        let one_pin_one_cat = test_items_popup(&items, &["pin-1", "cat-1"]);
        assert!(!one_pin_one_cat.rows[2].enabled);
        assert!(one_pin_one_cat.rows[4].enabled);
        assert_eq!(
            one_pin_one_cat.rows[4].action,
            Action::RemoveMany(vec!["pin-1".into()])
        );
    }

    #[test]
    fn rename_save_invalidates_item_caches_and_copy_clears_cut_ids() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        render::clear_caches();

        let dir = std::env::temp_dir().join(format!(
            "lumen-rename-copy-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.txt");
        std::fs::write(&file, b"hi").unwrap();

        unsafe {
            let test_hwnd = crate::window::hover_zoom_tests::TestHwnd::new(480, 320, 1.0);
            let mut item = crate::window::hover_zoom_tests::make_test_item("app-1", "OldName");
            item.target = file.to_string_lossy().into_owned();
            let mut app = crate::window::hover_zoom_tests::make_test_app(
                test_hwnd.0,
                1.0,
                false,
                vec![item],
            );

            let dummy = || render::Image::from_rgba(4, 4, vec![255u8; 64]).unwrap();
            app.labels.insert(
                "app-1".into(),
                (
                    LabelKey {
                        name: "OldName".into(),
                        width_q: 60,
                        dpi_bits: 1.0f32.to_bits(),
                        text_color: 0xffffff,
                    },
                    dummy(),
                ),
            );
            app.label_shadows.insert("app-1".into(), (2, dummy()));
            app.tile_cache.insert(
                "app-1".into(),
                (
                    TileKey {
                        name: "OldName".into(),
                        icon_id: 1,
                        dpi_bits: 1.0f32.to_bits(),
                        text_color: 0xffffff,
                        labels_visible: true,
                        icon_size: 48,
                        label_key: None,
                        size_q: [80, 80],
                    },
                    1.0,
                    dummy(),
                ),
            );
            app.zoomed_labels.insert(
                ("app-1".into(), 12),
                (
                    ZoomedLabelKey {
                        name: "OldName".into(),
                        width_q: 60,
                        font_size_q: 12,
                        dpi_bits: 1.0f32.to_bits(),
                        text_color: 0xffffff,
                        has_shadow: false,
                    },
                    1,
                    dummy(),
                    None,
                    None,
                ),
            );

            app.open_popup(test_hwnd.0, Kind::Rename("app-1".into()), [60., 120.]);
            let edit = app.popup.as_ref().unwrap().edit;
            SetWindowTextW(edit, wide("NewName").as_ptr());
            app.popup_action(test_hwnd.0, Action::Save("app-1".into()));

            assert_eq!(app.dock.items[0].name, "NewName");
            assert!(!app.labels.contains_key("app-1"));
            assert!(!app.label_shadows.contains_key("app-1"));
            assert!(!app.tile_cache.contains_key("app-1"));
            assert!(!app.zoomed_labels.iter().any(|((id, _), _)| id == "app-1"));

            app.clipboard_action(
                test_hwnd.0,
                &["app-1".into()],
                shell_ops::ClipboardMode::Cut,
            );
            assert!(app.cut_ids.contains("app-1"));
            assert!(app.cut_times.contains_key("app-1"));
            app.clipboard_action(
                test_hwnd.0,
                &["app-1".into()],
                shell_ops::ClipboardMode::Copy,
            );
            assert!(app.cut_ids.is_empty());
            assert!(app.cut_times.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_keyboard_nav_handles_partial_toolbar_and_scrolls_overflow_rows() {
        // Partially-enabled toolbar: shell:RecycleBinFolder has only Rename (index 2) enabled.
        let bin = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        let mut partial = test_items_popup(&[bin], &["bin"]);
        let tb = partial.toolbar.as_ref().unwrap();
        assert!(!tb[0].enabled && !tb[1].enabled && tb[2].enabled && !tb[3].enabled);

        assert_eq!(partial.handle_nav_key(39, 10.), None); // Right -> Toolbar(2)
        assert_eq!(partial.hover, Some(PopupTarget::Toolbar(2)));
        assert_eq!(partial.handle_nav_key(37, 20.), None); // Left clamps at Toolbar(2)
        assert_eq!(partial.hover, Some(PopupTarget::Toolbar(2)));
        assert_eq!(partial.handle_nav_key(39, 30.), None); // Right clamps at Toolbar(2)
        assert_eq!(partial.hover, Some(PopupTarget::Toolbar(2)));
        assert_eq!(partial.handle_nav_key(40, 40.), None); // Down -> Row(0) Open
        assert_eq!(partial.hover, Some(PopupTarget::Row(0)));
        assert_eq!(partial.handle_nav_key(38, 50.), None); // Up -> Toolbar(2)
        assert_eq!(partial.hover, Some(PopupTarget::Toolbar(2)));

        // Overflow row scrolling: 5 rows with slots = 2.
        let mut overflow = test_popup(Kind::Add);
        overflow.slots = 2;
        overflow.rows = (0..5)
            .map(|i| Row {
                label: format!("Row {i}"),
                action: Action::Files,
                icon: 0,
                enabled: true,
                danger: false,
            })
            .collect();
        overflow.hover_tweens = vec![crate::motion::Tween::fixed(0.); 5];
        overflow.handle_nav_key(40, 10.); // Row(0), scroll 0
        overflow.handle_nav_key(40, 20.); // Row(1), scroll 0
        assert_eq!(overflow.scroll, 0);
        overflow.handle_nav_key(40, 30.); // Row(2), scroll 1
        assert_eq!(overflow.hover, Some(PopupTarget::Row(2)));
        assert_eq!(overflow.scroll, 1);
        overflow.handle_nav_key(40, 40.); // Row(3), scroll 2
        assert_eq!(overflow.hover, Some(PopupTarget::Row(3)));
        assert_eq!(overflow.scroll, 2);
        overflow.handle_nav_key(38, 50.); // Row(2), scroll 2
        overflow.handle_nav_key(38, 60.); // Row(1), scroll 1
        assert_eq!(overflow.hover, Some(PopupTarget::Row(1)));
        assert_eq!(overflow.scroll, 1);
    }

    #[test]
    fn properties_row_placement_and_enablement() {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let pinned_local = test_item("pin-local", "PinnedLocal", &manifest, "folder");
        let mut cat_local = test_item("cat-local", "CatLocal", &manifest, "folder");
        cat_local.catalog = true;
        let mut cat_aumid = test_item("cat-aumid", "CatStore", "Pkg.Store_123!App", "aumid");
        cat_aumid.catalog = true;
        let pinned_aumid = test_item("pin-aumid", "PinStore", "Pkg.Pin_123!App", "aumid");
        let pinned_url = test_item("pin-url", "WebLink", "https://example.com", "url");
        let pinned_missing = test_item(
            "pin-missing",
            "Missing",
            r"Z:\definitely-nonexistent-lumen-test-path\missing.exe",
            "app",
        );
        let items = vec![
            pinned_local,
            cat_local,
            cat_aumid,
            pinned_aumid,
            pinned_url,
            pinned_missing,
        ];

        // Pinned local item: Properties immediately before "Remove from Lumen", enabled.
        let p_local = test_items_popup(&items, &["pin-local"]);
        let labels: Vec<&str> = p_local.rows.iter().map(|r| r.label.as_str()).collect();
        let prop_idx = labels.iter().position(|&l| l == "Properties").unwrap();
        let rem_idx = labels.iter().position(|&l| l == "Remove from Lumen").unwrap();
        assert_eq!(prop_idx + 1, rem_idx);
        assert!(p_local.rows[prop_idx].enabled);
        assert_eq!(p_local.rows[prop_idx].icon, 8);
        assert!(!p_local.rows[prop_idx].danger);
        assert_eq!(p_local.rows[prop_idx].action, Action::Properties("pin-local".into()));

        // Catalog local item: Properties immediately after "Pin to dock", enabled.
        let c_local = test_items_popup(&items, &["cat-local"]);
        let labels: Vec<&str> = c_local.rows.iter().map(|r| r.label.as_str()).collect();
        let pin_idx = labels.iter().position(|&l| l == "Pin to dock").unwrap();
        let prop_idx = labels.iter().position(|&l| l == "Properties").unwrap();
        assert_eq!(pin_idx + 1, prop_idx);
        assert!(c_local.rows[prop_idx].enabled);
        assert_eq!(c_local.rows[prop_idx].icon, 8);

        // Catalog AUMID item: Properties immediately after "Pin to dock", disabled.
        let c_aumid = test_items_popup(&items, &["cat-aumid"]);
        let labels: Vec<&str> = c_aumid.rows.iter().map(|r| r.label.as_str()).collect();
        let pin_idx = labels.iter().position(|&l| l == "Pin to dock").unwrap();
        let prop_idx = labels.iter().position(|&l| l == "Properties").unwrap();
        assert_eq!(pin_idx + 1, prop_idx);
        assert!(!c_aumid.rows[prop_idx].enabled);

        // Pinned non-file / missing items: Properties present before "Remove from Lumen", disabled.
        for id in ["pin-aumid", "pin-url", "pin-missing"] {
            let pop = test_items_popup(&items, &[id]);
            let labels: Vec<&str> = pop.rows.iter().map(|r| r.label.as_str()).collect();
            let prop_idx = labels.iter().position(|&l| l == "Properties").unwrap();
            let rem_idx = labels.iter().position(|&l| l == "Remove from Lumen").unwrap();
            assert_eq!(prop_idx + 1, rem_idx);
            assert!(!pop.rows[prop_idx].enabled, "{id} should have Properties disabled");
        }

        // Multi-selection keeps Properties hidden.
        let multi = test_items_popup(&items, &["pin-local", "cat-local"]);
        assert!(!multi.rows.iter().any(|r| r.label == "Properties"));
    }

    #[test]
    fn paint_popup_uses_settings_panel_surface_color() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        render::clear_caches();

        for light in [false, true] {
            unsafe {
                let test_hwnd = crate::window::hover_zoom_tests::TestHwnd::new(320, 260, 1.0);
                let mut app =
                    crate::window::hover_zoom_tests::make_test_app(test_hwnd.0, 1.0, light, vec![]);
                let mut popup = test_popup(Kind::Add);
                popup.rect = [16., 20., 260., 160.];
                popup.title = "Add".into();
                popup.subtitle = "SUB".into();
                app.popup = Some(popup);
                app.paint_time = 0.;

                let buf = crate::compositor::Buffer::plain(320, 260, 1.0).unwrap();
                app.paint_popup(buf.dc, test_hwnd.0);
                render::flush(buf.dc);
                let px = buf.snapshot();
                // Sample interior background band (y=72 is between subtitle [50..64] and rows [80..])
                let x = 138usize;
                let y = 72usize;
                let i = (y * 320 + x) * 4;
                assert_eq!(
                    [px[i + 2], px[i + 1], px[i], px[i + 3]],
                    [30, 32, 36, 255],
                    "light={light}: popup surface must match settings panel rgb(30, 32, 36)"
                );
            }
        }
    }

    #[test]
    fn recycle_bin_change_icon_opens_dual_icon_popup_and_updates_reset_visibility() {
        let _ui = crate::native_ui_test_lock();
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let bin = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        let app_item = test_item("app-1", "Folder", &manifest, "folder");

        // Context menu hides "Reset icon" when no custom icon is configured.
        let default_bin_popup = test_items_popup(&[bin.clone(), app_item.clone()], &["bin"]);
        assert!(default_bin_popup
            .rows
            .iter()
            .any(|r| r.label == "Change icon..." && r.action == Action::Icon("bin".into())));
        assert!(!default_bin_popup
            .rows
            .iter()
            .any(|r| r.label == "Reset icon"));

        // Context menu shows "Reset icon" when only Empty or only Full custom icon is set.
        let mut only_empty_bin = bin.clone();
        only_empty_bin.icon_empty = Some("native-custom-e.png".into());
        assert!(test_items_popup(&[only_empty_bin], &["bin"])
            .rows
            .iter()
            .any(|r| r.label == "Reset icon"));

        let mut only_full_bin = bin.clone();
        only_full_bin.icon_full = Some("native-custom-f.png".into());
        assert!(test_items_popup(&[only_full_bin], &["bin"])
            .rows
            .iter()
            .any(|r| r.label == "Reset icon"));

        unsafe {
            let test_hwnd = crate::window::hover_zoom_tests::TestHwnd::new(480, 320, 1.0);
            let mut app = crate::window::hover_zoom_tests::make_test_app(
                test_hwnd.0,
                1.0,
                false,
                vec![bin, app_item],
            );

            // Missing ID returns early without leaving a dangling popup.
            app.open_popup(
                test_hwnd.0,
                Kind::RecycleBinIcons("missing-bin".into()),
                [100., 220.],
            );
            assert!(app.popup.is_none());

            // Clicking "Change icon..." on Recycle Bin opens Kind::RecycleBinIcons in place.
            app.open_popup(test_hwnd.0, Kind::Items(vec!["bin".into()]), [80., 260.]);
            let initial_rect = app.popup.as_ref().unwrap().rect;
            app.popup_action(test_hwnd.0, Action::Icon("bin".into()));

            let popup = app
                .popup
                .as_ref()
                .expect("Recycle Bin Change icon should open RecycleBinIcons popup");
            assert_eq!(popup.kind, Kind::RecycleBinIcons("bin".into()));
            assert_eq!(popup.target_item_id(), Some("bin"));
            assert!(popup.targets_item("bin"));
            assert!(!popup.targets_item("app-1"));
            assert!(popup.target_item_ids().is_empty());
            assert!(popup.toolbar.is_none());
            assert!(popup.edit.is_null());
            assert_eq!(popup.title, "Change icon");
            assert_eq!(popup.subtitle, "RECYCLE BIN · EMPTY & FULL");
            assert!((popup.rect[0] - initial_rect[0]).abs() < 1e-3);
            let labels: Vec<&str> = popup.rows.iter().map(|r| r.label.as_str()).collect();
            assert_eq!(labels, vec!["Empty icon...", "Full icon..."]);
            assert_eq!(popup.rows[0].action, Action::IconEmpty("bin".into()));
            assert_eq!(popup.rows[1].action, Action::IconFull("bin".into()));
            assert!(popup.rows.iter().all(|r| r.icon == 3 && r.enabled && !r.danger));

            // Non-Recycle-Bin items must NOT open Kind::RecycleBinIcons (test helper check).
            assert!(!app.dock.items[1].is_recycle_bin());
        }
    }

    #[test]
    fn recycle_bin_dual_icon_popup_hit_testing_keyboard_nav_and_painting() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();
        render::clear_caches();

        let mut bin = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        bin.icon_empty = Some("native-custom-empty.png".into());
        bin.icon_full = Some("native-custom-full.png".into());

        unsafe {
            let test_hwnd = crate::window::hover_zoom_tests::TestHwnd::new(360, 320, 1.0);
            let mut app = crate::window::hover_zoom_tests::make_test_app(
                test_hwnd.0,
                1.0,
                false,
                vec![bin],
            );
            app.open_popup(
                test_hwnd.0,
                Kind::RecycleBinIcons("bin".into()),
                [40., 280.],
            );
            {
                let popup = app.popup.as_mut().unwrap();
                assert_eq!(popup.list_top_offset(), 60.);
                let labels: Vec<&str> = popup.rows.iter().map(|r| r.label.as_str()).collect();
                assert_eq!(
                    labels,
                    vec![
                        "Empty icon...",
                        "Full icon...",
                        "Reset Empty icon",
                        "Reset Full icon",
                    ]
                );

                // Hit testing all 4 rows.
                let x = popup.rect[0] + 40.;
                for idx in 0..4 {
                    let y = popup.rect[1] + 60. + idx as f32 * 32. + 10.;
                    assert_eq!(popup.hit([x, y]), Some(PopupTarget::Row(idx)));
                }
                assert_eq!(popup.hit([x, popup.rect[1] + 20.]), None);

                // Keyboard nav: Left/Right are no-ops without toolbar; Up/Down/Enter navigate rows.
                assert_eq!(popup.handle_nav_key(39, 10.), None);
                assert_eq!(popup.hover, None);
                assert_eq!(popup.handle_nav_key(40, 20.), None);
                assert_eq!(popup.hover, Some(PopupTarget::Row(0)));
                assert_eq!(
                    popup.handle_nav_key(13, 30.),
                    Some(Action::IconEmpty("bin".into()))
                );
                assert_eq!(popup.handle_nav_key(40, 40.), None);
                assert_eq!(popup.hover, Some(PopupTarget::Row(1)));
                assert_eq!(
                    popup.handle_nav_key(13, 50.),
                    Some(Action::IconFull("bin".into()))
                );
                assert_eq!(popup.handle_nav_key(40, 60.), None);
                assert_eq!(
                    popup.handle_nav_key(13, 70.),
                    Some(Action::ResetIconEmpty("bin".into()))
                );
                assert_eq!(popup.handle_nav_key(40, 80.), None);
                assert_eq!(
                    popup.handle_nav_key(13, 90.),
                    Some(Action::ResetIconFull("bin".into()))
                );
            }

            // Paint popup after open tween settles and verify surface + text pixels.
            app.paint_time = app.now() + 300.0;
            let buf = crate::compositor::Buffer::plain(360, 320, 1.0).unwrap();
            app.paint_popup(buf.dc, test_hwnd.0);
            render::flush(buf.dc);
            let px = buf.snapshot();
            let rect = app.popup.as_ref().unwrap().rect;
            let sample_x = ((rect[0] + rect[2]) * 0.5).round() as usize;
            let sample_y = (rect[1] + 50.).round() as usize;
            let i = (sample_y * 360 + sample_x) * 4;
            assert_eq!([px[i + 2], px[i + 1], px[i], px[i + 3]], [30, 32, 36, 255]);
        }
    }

    #[test]
    fn recycle_bin_icon_mutation_preserves_other_state_and_migrates_legacy_icon() {
        // 1. Fresh Recycle Bin: setting only Empty keeps Full as None (Shell fallback).
        let mut fresh = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        apply_recycle_bin_icon_file(&mut fresh, false, "native-custom-e1.png".into());
        assert_eq!(fresh.icon, None);
        assert_eq!(fresh.icon_empty.as_deref(), Some("native-custom-e1.png"));
        assert_eq!(fresh.icon_full, None);
        assert!(fresh.has_custom_empty_icon());
        assert!(!fresh.has_custom_full_icon());
        assert!(fresh.has_custom_icon());
        assert_eq!(
            fresh.resolved_custom_icon(false),
            Some("native-custom-e1.png")
        );
        assert_eq!(fresh.resolved_custom_icon(true), None);

        // Popup model shows only "Reset Empty icon" when only Empty is customized.
        let (_, _, rows) = build_recycle_bin_icons_popup_model(&[fresh.clone()], "bin").unwrap();
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Empty icon...", "Full icon...", "Reset Empty icon"]);

        // Now set Full icon independently -> Empty is preserved.
        apply_recycle_bin_icon_file(&mut fresh, true, "native-custom-f1.png".into());
        assert_eq!(fresh.icon_empty.as_deref(), Some("native-custom-e1.png"));
        assert_eq!(fresh.icon_full.as_deref(), Some("native-custom-f1.png"));
        assert_eq!(
            fresh.resolved_custom_icon(false),
            Some("native-custom-e1.png")
        );
        assert_eq!(
            fresh.resolved_custom_icon(true),
            Some("native-custom-f1.png")
        );

        // 2. Legacy single custom icon migration when changing Empty only.
        let mut legacy_e = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        legacy_e.icon = Some("native-custom-legacy.png".into());
        apply_recycle_bin_icon_file(&mut legacy_e, false, "native-custom-new-e.png".into());
        assert_eq!(legacy_e.icon, None);
        assert_eq!(
            legacy_e.icon_empty.as_deref(),
            Some("native-custom-new-e.png")
        );
        assert_eq!(
            legacy_e.icon_full.as_deref(),
            Some("native-custom-legacy.png")
        );

        // 3. Legacy single custom icon migration when changing Full only.
        let mut legacy_f = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        legacy_f.icon = Some("native-custom-legacy.png".into());
        apply_recycle_bin_icon_file(&mut legacy_f, true, "native-custom-new-f.png".into());
        assert_eq!(legacy_f.icon, None);
        assert_eq!(
            legacy_f.icon_empty.as_deref(),
            Some("native-custom-legacy.png")
        );
        assert_eq!(
            legacy_f.icon_full.as_deref(),
            Some("native-custom-new-f.png")
        );

        // 4. Legacy Electron non-custom hash is cleared so unconfigured state uses live Shell icon.
        let mut electron_legacy =
            test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        electron_legacy.icon = Some("abcdef123456.png".into());
        apply_recycle_bin_icon_file(
            &mut electron_legacy,
            false,
            "native-custom-only-e.png".into(),
        );
        assert_eq!(electron_legacy.icon, None);
        assert_eq!(
            electron_legacy.icon_empty.as_deref(),
            Some("native-custom-only-e.png")
        );
        assert_eq!(electron_legacy.icon_full, None);
        assert_eq!(electron_legacy.resolved_custom_icon(true), None);

        // 5. Monotonic filename generator never collides across consecutive calls.
        let f1 = next_custom_icon_filename();
        let f2 = next_custom_icon_filename();
        assert_ne!(f1, f2);
        assert!(f1.starts_with("native-custom-") && f1.ends_with(".png"));
        assert!(f2.starts_with("native-custom-") && f2.ends_with(".png"));
    }

    #[test]
    fn recycle_bin_reset_actions_handle_individual_legacy_and_all_resets() {
        let _ui = crate::native_ui_test_lock();
        let _runtime = render::Runtime::start().unwrap();

        // Legacy individual reset preserves the other state.
        let mut legacy_empty_reset =
            test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        legacy_empty_reset.icon = Some("native-custom-old.png".into());
        reset_recycle_bin_icon_state(&mut legacy_empty_reset, false);
        assert_eq!(legacy_empty_reset.icon, None);
        assert_eq!(legacy_empty_reset.icon_empty, None);
        assert_eq!(
            legacy_empty_reset.icon_full.as_deref(),
            Some("native-custom-old.png")
        );

        let mut legacy_full_reset =
            test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
        legacy_full_reset.icon = Some("native-custom-old.png".into());
        reset_recycle_bin_icon_state(&mut legacy_full_reset, true);
        assert_eq!(legacy_full_reset.icon, None);
        assert_eq!(
            legacy_full_reset.icon_empty.as_deref(),
            Some("native-custom-old.png")
        );
        assert_eq!(legacy_full_reset.icon_full, None);

        // Popup actions invalidate caches and update item fields for Reset Empty, Reset Full, Reset All.
        unsafe {
            let test_hwnd = crate::window::hover_zoom_tests::TestHwnd::new(360, 260, 1.0);
            let mut bin = test_item("bin", "Recycle Bin", "shell:RecycleBinFolder", "shell");
            bin.icon_empty = Some("native-custom-e.png".into());
            bin.icon_full = Some("native-custom-f.png".into());
            let mut app = crate::window::hover_zoom_tests::make_test_app(
                test_hwnd.0,
                1.0,
                false,
                vec![bin],
            );
            let dummy = || render::Image::from_rgba(4, 4, vec![255u8; 64]).unwrap();
            app.icons.insert("bin".into(), Icon::Image(dummy()));

            app.popup_action(test_hwnd.0, Action::ResetIconEmpty("bin".into()));
            assert!(!app.icons.contains_key("bin"));
            assert_eq!(app.dock.items[0].icon_empty, None);
            assert_eq!(
                app.dock.items[0].icon_full.as_deref(),
                Some("native-custom-f.png")
            );

            app.icons.insert("bin".into(), Icon::Image(dummy()));
            app.popup_action(test_hwnd.0, Action::ResetIconFull("bin".into()));
            assert!(!app.icons.contains_key("bin"));
            assert_eq!(app.dock.items[0].icon_empty, None);
            assert_eq!(app.dock.items[0].icon_full, None);

            app.dock.items[0].icon = Some("native-custom-legacy.png".into());
            app.dock.items[0].icon_empty = Some("native-custom-e.png".into());
            app.dock.items[0].icon_full = Some("native-custom-f.png".into());
            app.icons.insert("bin".into(), Icon::Image(dummy()));
            app.popup_action(test_hwnd.0, Action::ResetIcon("bin".into()));
            assert!(!app.icons.contains_key("bin"));
            assert_eq!(app.dock.items[0].icon, None);
            assert_eq!(app.dock.items[0].icon_empty, None);
            assert_eq!(app.dock.items[0].icon_full, None);
            assert!(!app.dock.items[0].has_custom_icon());
        }
    }
}
