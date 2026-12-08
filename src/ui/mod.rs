//! Morceaux de l'interface ; `app` les assemble.

pub mod dialogs;
pub mod extras;
pub mod finder;
pub mod history;
pub mod map_view;
pub mod menu;
pub mod palette;
pub mod panels;
pub mod partition;
pub mod sidebar;
pub mod style;
pub mod tree_panel;
pub mod widgets;

use diskray::i18n::{fmt_size, trf};
use diskray::tree::Tree;

/// Texte d'info-bulle : les deux tailles quand elles diffèrent.
pub fn sizes_text(tree: &Tree, n: u32) -> String {
    let (l, a) = (fmt_size(tree.logical(n)), fmt_size(tree.alloc_size(n)));
    if l == a {
        l
    } else {
        trf("{} (sur disque : {})", &[&l, &a])
    }
}
