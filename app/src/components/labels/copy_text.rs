//! CopyText: words a person can select with the mouse and copy, drawn as the text around them.

use gpui::{ElementId, SharedString};
use gpui_base::SelectableText;

/// `text` as it is, with no Markdown read in it. `id` is its identity among the elements around
/// it, which keeps what is selected between frames.
pub fn copy_text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> SelectableText {
    SelectableText::new(id, text)
}
