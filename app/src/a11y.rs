//! Describes the window to screen readers through UI Automation, using AccessKit.
//! The tree is built from what the last frame drew, and only while an assistive technology is listening.
use crate::gfx::{R, r};
use crate::ui::{Act, Field, Modal, Screen, Ui};
use accesskit::*;
use accesskit_windows::Adapter;
use nex_core::lang::t;
use parking_lot::Mutex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_A11Y: u32 = WM_APP + 4;
const ROOT: NodeId = NodeId(1);
const LIST: NodeId = NodeId(2);

/// A control drawn in the current frame.
#[derive(Clone)]
pub struct Stop {
    pub q: R,
    pub clip: Option<R>,
    pub act: Act,
    pub role: Role,
    pub name: String,
    /// Selected or checked, for controls that have such a state.
    pub on: Option<bool>,
}

type Requests = Arc<Mutex<Vec<ActionRequest>>>;
struct Bridge {
    adapter: Adapter,
    requests: Requests,
}
thread_local! {
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    static ACTS: RefCell<HashMap<NodeId, Act>> = RefCell::new(HashMap::new());
}

struct Handler(Requests, isize);
impl ActionHandler for Handler {
    fn do_action(&mut self, q: ActionRequest) {
        self.0.lock().push(q);
        unsafe {
            let _ = PostMessageW(Some(HWND(self.1 as _)), WM_A11Y, WPARAM(0), LPARAM(0));
        }
    }
}
struct Later;
impl ActivationHandler for Later {
    /// The next frame provides the tree.
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        None
    }
}

/// Must run before the window can receive WM_GETOBJECT.
pub fn init(h: HWND) {
    let requests = Requests::default();
    let adapter = Adapter::new(h, false, Handler(requests.clone(), h.0 as isize));
    BRIDGE.set(Some(Bridge { adapter, requests }));
}
pub fn end() {
    BRIDGE.take();
}
pub fn get_object(w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let r = BRIDGE.with(|b| b.try_borrow_mut().ok()?.as_mut()?.adapter.handle_wm_getobject(w, l, &mut Later));
    r.map(Into::into)
}
pub fn focus(on: bool) {
    let e = BRIDGE.with(|b| b.try_borrow_mut().ok()?.as_mut()?.adapter.update_window_focus_state(on));
    if let Some(e) = e {
        e.raise();
    }
}
/// `tree` is only called when somebody is listening. Raising events can call back into the window procedure,
/// so nothing may be borrowed at that point.
pub fn update(tree: impl FnOnce() -> TreeUpdate) {
    let e = BRIDGE.with(|b| b.try_borrow_mut().ok()?.as_mut()?.adapter.update_if_active(tree));
    if let Some(e) = e {
        e.raise();
    }
}
pub fn requests() -> Vec<ActionRequest> {
    BRIDGE.with(|b| b.borrow().as_ref().map(|b| std::mem::take(&mut *b.requests.lock())).unwrap_or_default())
}
pub fn act_of(id: NodeId) -> Option<Act> {
    ACTS.with(|a| a.borrow().get(&id).cloned())
}

fn hash(s: &str) -> NodeId {
    let h = s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    NodeId(h | 1 << 63)
}

pub fn empty() -> TreeUpdate {
    TreeUpdate { nodes: vec![(ROOT, Node::new(Role::Window))], tree: Some(TreeInfo::new(ROOT)), tree_id: TreeId::ROOT, focus: ROOT }
}

impl Ui {
    fn stop_id(&self, a: &Act) -> NodeId {
        match a {
            // Items are known by what they are, not by where they are in the list.
            Act::Item(i) => hash(&format!("item {}", self.items.get(*i).map_or("", |x| &x.id))),
            Act::Check(i) => hash(&format!("check {}", self.items.get(*i).map_or("", |x| &x.id))),
            a => hash(&format!("{a:?}")),
        }
    }

    pub fn tree(&self) -> TreeUpdate {
        let k = self.g.dpi as f64 / 96.0;
        let rect = |q: R| Rect { x0: q.x as f64 * k, y0: q.y as f64 * k, x1: q.right() as f64 * k, y1: q.bottom() as f64 * k };
        let mut root = Node::new(Role::Window);
        root.set_label("NexDrive");
        root.set_bounds(rect(r(0.0, 0.0, self.w, self.h)));
        let mut list = Node::new(Role::ListBox);
        list.set_label(t("Danh sách file", "Files"));
        list.set_bounds(rect(self.content()));
        list.set_multiselectable();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut acts = HashMap::new();
        let mut in_root = vec![];
        let mut in_list = vec![];

        for (i, s) in self.says.iter().enumerate() {
            let id = hash(&format!("say {i} {}", s.1));
            let mut n = Node::new(Role::Label);
            n.set_value(s.1.as_str());
            n.set_bounds(rect(s.0));
            in_root.push(id);
            nodes.push((id, n));
        }
        for s in &self.stops {
            let id = self.stop_id(&s.act);
            // The same button can be drawn twice, and boxes to tick repeat what the item already says.
            if acts.contains_key(&id) || matches!(s.act, Act::Check(_)) {
                continue;
            }
            let mut n = Node::new(s.role);
            n.set_label(s.name.as_str());
            n.set_bounds(rect(s.q));
            n.add_action(Action::Click);
            n.add_action(Action::Focus);
            match (s.role, s.on) {
                (Role::Switch | Role::RadioButton, Some(on)) => n.set_toggled(on.into()),
                (_, Some(on)) => n.set_selected(on),
                _ => {}
            }
            if let Act::Focus(f) = s.act {
                let e = match f {
                    Field::Search => &self.search,
                    Field::B => &self.fb,
                    _ => &self.fa,
                };
                // Never expose what is typed into a password box.
                let text = if e.secret { "•".repeat(e.text.len()) } else { e.get() };
                n.set_value(text);
                n.add_action(Action::SetValue);
            }
            if let Act::Item(i) = s.act {
                n.set_position_in_set(i);
                n.set_size_of_set(self.items.len());
                in_list.push(id);
            } else {
                in_root.push(id);
            }
            acts.insert(id, s.act.clone());
            nodes.push((id, n));
        }
        for s in self.notices() {
            let id = hash(&format!("notice {s}"));
            if in_root.contains(&id) {
                continue;
            }
            let mut n = Node::new(Role::Status);
            n.set_label(s);
            n.set_live(Live::Polite);
            in_root.push(id);
            nodes.push((id, n));
        }

        let front = !matches!(self.screen, Screen::Main) || self.modal.is_some() || self.menu.is_some() || self.viewer.is_some();
        let has_list = !front && !self.items.is_empty();
        let focus = if self.focus != Field::None {
            self.stop_id(&Act::Focus(self.focus))
        } else if let Some(a) = &self.kf {
            self.stop_id(a)
        } else if let Some(i) = self.cursor().filter(|_| has_list) {
            self.stop_id(&Act::Item(i))
        } else if has_list {
            LIST
        } else {
            ROOT
        };
        if has_list {
            list.set_children(in_list);
            in_root.push(LIST);
            nodes.push((LIST, list));
        } else {
            nodes.retain(|n| !in_list.contains(&n.0));
        }
        root.set_children(in_root);
        nodes.push((ROOT, root));
        // An item can be selected and scrolled out of view.
        let focus = if nodes.iter().any(|n| n.0 == focus) { focus } else if has_list { LIST } else { ROOT };
        ACTS.set(acts);
        TreeUpdate { nodes, tree: Some(TreeInfo::new(ROOT)), tree_id: TreeId::ROOT, focus }
    }

    /// Carries out what a screen reader asked for.
    pub fn a11y_action(&mut self, q: ActionRequest) {
        let Some(a) = act_of(q.target_node) else { return };
        // The screen may have changed since the request was made.
        if !self.stops.iter().any(|s| s.act == a) {
            return;
        }
        match (q.action, a) {
            (Action::SetValue, Act::Focus(f)) => {
                self.set_focus(Some(Act::Focus(f)));
                if let Some(ActionData::Value(v)) = q.data
                    && let Some((e, _)) = self.field()
                {
                    e.select_all();
                    self.typed(&v);
                }
            }
            (Action::Focus, a) | (Action::Click, a @ Act::Focus(_)) => self.set_focus(Some(a)),
            // Like the mouse: one press selects, another one opens.
            (Action::Click, Act::Item(i)) => {
                if self.cursor() == Some(i) && self.items.get(i).is_some_and(|x| self.sel.contains(&x.id)) {
                    self.open(i)
                } else {
                    self.pick(i)
                }
            }
            (Action::Click, a) => {
                let dialog = matches!(self.modal, Some(Modal::Settings));
                self.act(a);
                if !dialog {
                    self.kf = None;
                }
            }
            _ => {}
        }
    }
}
