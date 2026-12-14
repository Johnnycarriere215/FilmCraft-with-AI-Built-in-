//! The Agent panel folds away whole: its collapse and the header's Agent button hide that panel
//! alone, and the header's button shows it again. The panels beside it keep their place, so the user
//! can keep working while the agents run in the background.
//!
//! The panel's terminal draws a block-cursor glyph the headless test font does not carry, so these
//! checks work on the layout and draw no frame of the panel itself.

use crate::support::{Drive, Launch, builder, demo_session, driver};
use craft_behavior::dock::Action;
use filmcraft_ui_egui::dock::{LayoutExt as _, PanelKind};

driver!(Driver);

impl Driver {
    fn demo() -> Self {
        Self::open(demo_session(), builder())
    }
}

/// A minimize on the Agent panel hides only that panel: Tools, Timeline, Program and the Project
/// panel stay where they were, and a restore brings the Agent panel back.
#[test]
fn the_agent_panel_folds_away_alone() {
    let mut d = Driver::demo();
    d.app().show_panel(PanelKind::Terminal);
    assert!(d.app().ui.dock.contains(&PanelKind::Terminal), "the Agent panel opens");

    d.app().apply_dock(Action::set_minimized(PanelKind::Terminal, true)).expect("the collapse hides the Agent panel");
    assert!(!d.app().ui.dock.contains(&PanelKind::Terminal), "the Agent panel is hidden");
    for panel in [PanelKind::Project, PanelKind::Tools, PanelKind::Timeline, PanelKind::Program] {
        assert!(d.app().ui.dock.contains(&panel), "{panel:?} keeps its place");
    }

    d.app().apply_dock(Action::set_minimized(PanelKind::Terminal, false)).expect("the Agent button shows it again");
    assert!(d.app().ui.dock.is_visible(PanelKind::Terminal), "the Agent panel is back");
}
