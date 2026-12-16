//! What is open over a window's page: a part that opens over it calls [`hold`] in each frame it
//! is open in, Escape goes to the one on top alone, and the page's own keys ask [`covered`].

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gpui::{App, BorrowAppContext, Entity, Global, SharedString, Subscription, Window, WindowId};

/// How far over the page a part lies, the lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Dialog,
    /// A message, which covers none of the page's work.
    Toast,
    Menu,
}

type OnEscape = Rc<dyn Fn(&mut Window, &mut App)>;

struct Open {
    window: WindowId,
    layer: Layer,
    on_escape: RefCell<Option<OnEscape>>,
}

/// The parts open in every window, the newest last. Each is kept by its own element.
#[derive(Default)]
struct Stack {
    open: Vec<Weak<Open>>,
    keys: Option<Subscription>,
    /// Whether a part here took the key now pressed.
    took: bool,
}

impl Global for Stack {}

/// The parts open in `window`.
fn open(window: &Window, cx: &App) -> Vec<Rc<Open>> {
    let id = window.window_handle().window_id();
    cx.try_global::<Stack>()
        .into_iter()
        .flat_map(|stack| stack.open.iter().filter_map(Weak::upgrade))
        .filter(|part| part.window == id)
        .collect()
}

/// Whether a dialog or a menu is open over the page, so a key the page takes is not for it.
pub fn covered(window: &Window, cx: &App) -> bool {
    open(window, cx).iter().any(|o| o.layer != Layer::Toast)
}

/// Whether a part open over the page took the key now pressed. GPUI still gives such a key to the
/// first listener of its capture phase, which asks this and leaves the key alone.
pub fn took(cx: &App) -> bool {
    cx.try_global::<Stack>().is_some_and(|stack| stack.took)
}

/// Keeps the part `id` open on its `layer` until a frame that does not call this, with what
/// Escape does while nothing lies over it.
pub fn hold(
    id: impl Into<SharedString>,
    layer: Layer,
    on_escape: Option<OnEscape>,
    window: &mut Window,
    cx: &mut App,
) {
    let key = format!("{}-open", id.into());
    let part: Entity<Rc<Open>> = window.use_keyed_state(key, cx, |window, cx| {
        let part = Rc::new(Open {
            window: window.window_handle().window_id(),
            layer,
            on_escape: RefCell::default(),
        });
        if !cx.has_global::<Stack>() {
            cx.set_global(Stack::default());
        }
        let first = cx.global::<Stack>().keys.is_none();
        let keys = first.then(|| cx.intercept_keystrokes(escape));
        cx.update_global::<Stack, _>(|stack, _| {
            stack.open.retain(|o| o.strong_count() > 0);
            stack.open.push(Rc::downgrade(&part));
            stack.keys = stack.keys.take().or(keys);
        });
        part
    });
    *part.read(cx).on_escape.borrow_mut() = on_escape;
}

/// Closes every menu open in `window`, as Escape does, for a page whose facts are no longer those
/// the menus were opened on. Dialogs and messages stay.
pub fn close_menus(window: &mut Window, cx: &mut App) {
    for part in open(window, cx) {
        let close = part.on_escape.borrow().clone();
        if let Some(close) = close.filter(|_| part.layer == Layer::Menu) {
            close(window, cx);
        }
    }
}

/// Gives Escape to the part on top, before anything else in the window takes it.
fn escape(event: &gpui::KeystrokeEvent, window: &mut Window, cx: &mut App) {
    cx.global_mut::<Stack>().took = false;
    if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
        return;
    }
    let top = open(window, cx).into_iter().max_by_key(|o| o.layer);
    let Some(handler) = top.and_then(|o| o.on_escape.borrow().clone()) else {
        return;
    };
    cx.global_mut::<Stack>().took = true;
    cx.stop_propagation();
    handler(window, cx);
}
