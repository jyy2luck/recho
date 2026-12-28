use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(super) struct DragItem {
    pub(super) kind: &'static str,
    pub(super) id: String,
    title: String,
    pub(super) parent: String,
}

impl Render for DragItem {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::new(window);
        div()
            .bg(c.chrome)
            .text_color(c.text)
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .child(self.title.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Region {
    Before,
    Into,
    After,
}

pub(super) fn inside(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(super) fn allowed(folders: &Value, kind: &str, source: &str, parent: &str) -> bool {
    if kind == "request" {
        return !parent.is_empty();
    }
    if kind != "folder" || inside(parent, source) {
        return false;
    }
    let name = source.rsplit('/').next().unwrap_or_default();
    let destination = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    };
    destination == source
        || !items(folders)
            .iter()
            .any(|folder| inside(text(&folder["id"]), &destination))
}

impl DragItem {
    pub(super) fn variable(index: usize, label: &str) -> Self {
        Self {
            kind: "variable",
            id: index.to_string(),
            title: label.into(),
            parent: String::new(),
        }
    }
    fn region(&self, target: &Self, fraction: f32) -> Option<Region> {
        if self.kind == "variable" {
            return None;
        }
        if self.kind == target.kind && self.id == target.id {
            return None;
        }
        if target.kind == "environment" || self.kind == "environment" {
            return (target.kind == self.kind && target.id != "global" && self.id != "global")
                .then_some(Region::Into);
        }
        if target.kind == "folder" && (0.25..=0.75).contains(&fraction) {
            return Some(Region::Into);
        }
        (self.kind == target.kind).then_some(if fraction <= 0.5 {
            Region::Before
        } else {
            Region::After
        })
    }
}

pub(super) trait DragRow {
    fn draggable(
        self,
        kind: &'static str,
        node: &Value,
        parent: &str,
        c: Colors,
        cx: &Context<Api>,
    ) -> Self;
}

impl<T: StatefulInteractiveElement> DragRow for T {
    fn draggable(
        self,
        kind: &'static str,
        node: &Value,
        parent: &str,
        c: Colors,
        cx: &Context<Api>,
    ) -> Self {
        let target = DragItem {
            kind,
            id: text(&node["id"]).to_owned(),
            title: text(&node["name"]).to_owned(),
            parent: parent.to_owned(),
        };
        if target.kind == "environment" && target.id == "global" {
            return self;
        }
        let zone = Rc::new(Cell::new(0.5));
        let moving = zone.clone();
        let paint = zone.clone();
        let preview = target.clone();
        self.on_drag_move::<DragItem>(move |event, w, _| {
            if event.bounds.contains(&event.event.position) {
                let y = (event.event.position.y - event.bounds.origin.y) / event.bounds.size.height;
                if moving.replace(y) != y {
                    w.refresh();
                }
            }
        })
        .drag_over::<DragItem>(move |style, source, _, _| {
            match source.region(&preview, paint.get()) {
                Some(Region::Before) => style.border_t_2().border_color(c.focus),
                Some(Region::After) => style.border_b_2().border_color(c.focus),
                Some(Region::Into) => style.bg(c.selected).border_1().border_color(c.focus),
                None => style,
            }
        })
        .on_drag(target.clone(), |payload, _, _, cx| {
            cx.new(|_| payload.clone())
        })
        .on_drop(cx.listener(move |api, source: &DragItem, _, cx| {
            cx.stop_propagation();
            let Some(side) = source.region(&target, zone.get()) else {
                return;
            };
            if kind == "environment" {
                api.collection(
                    json!({"type":"move_environment","id":source.id,"target":target.id}),
                    Pending::Moved(Value::Null),
                );
            } else {
                let parent = if side == Region::Into {
                    &target.id
                } else {
                    &target.parent
                };
                api.move_item(
                    source.kind,
                    &source.id,
                    parent,
                    (side != Region::Into).then_some(target.id.as_str()),
                    side == Region::After,
                );
            }
            cx.notify();
        }))
    }
}

impl Api {
    pub(super) fn move_item(
        &mut self,
        kind: &str,
        id: &str,
        parent: &str,
        anchor: Option<&str>,
        after: bool,
    ) {
        if !allowed(&self.catalog["folders"], kind, id, parent) {
            self.status(tr("无法移动到此位置"), true);
            return;
        }
        if self
            .pending
            .values()
            .any(|(_, op)| matches!(op, Pending::Moved(_)))
        {
            return;
        }
        let action = json!({"type":"move","kind":kind,"id":id,"parent":parent,"anchor":anchor,"after":after});
        self.collection(action.clone(), Pending::Moved(action));
    }
    pub(super) fn moved(&mut self, action: &Value, result: &Value) {
        let from = text(&action["id"]);
        let to = text(&result["id"]);
        if action["kind"] == "folder" && !to.is_empty() && from != to {
            let remap = |path: String| {
                if inside(&path, from) {
                    format!("{to}{}", &path[from.len()..])
                } else {
                    path
                }
            };
            self.collapsed = std::mem::take(&mut self.collapsed)
                .into_iter()
                .map(remap)
                .collect();
            self.folder = remap(std::mem::take(&mut self.folder));
        }
        if let Some(parent) = action["parent"].as_str() {
            self.collapsed.retain(|path| !inside(parent, path));
        }
        if self.sheet.as_ref().is_some_and(|s| s.title == "移动") {
            self.dismiss();
        }
        self.list();
    }
}

#[cfg(test)]
mod tests {
    use super::{DragItem, Region, allowed};
    use serde_json::json;
    #[test]
    fn folder_moves_reject_cycles_and_duplicate_paths() {
        let folders = json!([{"id":"a"},{"id":"a/b"},{"id":"c/b/sub"},{"id":"other"}]);
        assert!(!allowed(&folders, "folder", "a", "a/b"));
        assert!(!allowed(&folders, "folder", "a/b", "c"));
        assert!(allowed(&folders, "folder", "a/b", ""));
        assert!(allowed(&folders, "folder", "a/b", "a"));
        assert!(allowed(&folders, "folder", "a/b", "other"));
        assert!(!allowed(&folders, "request", "r", ""));
    }
    #[test]
    fn drop_zones_match_sibling_and_nested_moves() {
        let item = |kind, id: &str| DragItem {
            kind,
            id: id.to_owned(),
            parent: String::new(),
            title: String::new(),
        };
        let folder = item("folder", "a");
        let request = item("request", "q");
        let second = item("request", "r");
        assert_eq!(request.region(&folder, 0.5), Some(Region::Into));
        assert_eq!(request.region(&folder, 0.85), None);
        assert_eq!(request.region(&second, 0.3), Some(Region::Before));
        assert_eq!(request.region(&second, 0.8), Some(Region::After));
        assert_eq!(request.region(&request, 0.2), None);
        assert_eq!(
            item("environment", "e").region(&item("environment", "global"), 0.45),
            None
        );
    }
}
