//! Pointer shapes for the X11 backend (iwannaread patch 0004): iced's
//! `mouse::Interaction` to X cursors, loaded from the user's Xcursor theme
//! (`Xcursor.theme`, `XCURSOR_THEME`, `XCURSOR_PATH`) by name, falling back
//! to the core "cursor" font when no theme has it (x11rb's `cursor` module).



use iced_core::mouse::Interaction;
use x11rb::connection::Connection;
use x11rb::cursor::Handle;
use x11rb::resource_manager;

/// Names to try for a shape: the CSS name current themes use, then the
/// legacy X names the cursor font knows.
pub fn names(i: Interaction) -> &'static [&'static str] {
    use Interaction as I;
    match i {
        I::None | I::Idle => &["default", "left_ptr"],
        I::Hidden => &[],
        I::ContextMenu => &["context-menu", "left_ptr"],
        I::Help => &["help", "question_arrow"],
        I::Pointer => &["pointer", "hand2"],
        I::Progress => &["progress", "left_ptr_watch", "watch"],
        I::Wait => &["wait", "watch"],
        I::Cell => &["cell", "plus"],
        I::Crosshair => &["crosshair", "cross"],
        I::Text => &["text", "xterm"],
        I::Alias => &["alias", "link"],
        I::Copy => &["copy", "plus"],
        I::Move => &["move", "fleur"],
        I::NoDrop => &["no-drop", "circle"],
        I::NotAllowed => &["not-allowed", "circle"],
        I::Grab => &["grab", "openhand", "hand1"],
        I::Grabbing => &["grabbing", "closedhand", "fleur"],
        I::ResizingHorizontally => &["ew-resize", "sb_h_double_arrow"],
        I::ResizingVertically => &["ns-resize", "sb_v_double_arrow"],
        I::ResizingDiagonallyUp => &["nesw-resize", "top_right_corner"],
        I::ResizingDiagonallyDown => &["nwse-resize", "bottom_right_corner"],
        I::ResizingColumn => &["col-resize", "sb_h_double_arrow"],
        I::ResizingRow => &["row-resize", "sb_v_double_arrow"],
        I::AllScroll => &["all-scroll", "fleur"],
        I::ZoomIn => &["zoom-in", "plus"],
        I::ZoomOut => &["zoom-out", "left_ptr"],
    }
}

/// Loaded cursors, by shape. Cursor 0 (`None`) means the parent's: the
/// default arrow.
pub struct Cursors {
    handle: Option<Handle>,
    loaded: Vec<(Interaction, u32)>,
    /// An invisible cursor for `Interaction::Hidden`.
    blank: Option<u32>,
}

impl Cursors {
    pub fn new(conn: &impl Connection, screen: usize) -> Self {
        let db = resource_manager::new_from_default(conn).ok();
        let handle = db
            .as_ref()
            .and_then(|db| Handle::new(conn, screen, db).ok())
            .and_then(|c| c.reply().ok());
        if handle.is_none() {
            tracing::warn!("x11: no cursor handle; the pointer keeps its default shape");
        }
        Self {
            handle,
            loaded: Vec::new(),
            blank: None,
        }
    }

    /// The cursor for `i`; 0 (the default arrow) when none could be loaded.
    pub fn get(&mut self, conn: &impl Connection, i: Interaction) -> u32 {
        if let Some((_, c)) = self.loaded.iter().find(|(k, _)| *k == i) {
            return *c;
        }
        let c = if i == Interaction::Hidden {
            self.blank(conn)
        } else {
            self.handle.as_ref().map_or(0, |h| {
                names(i)
                    .iter()
                    .find_map(|n| h.load_cursor(conn, n).ok().filter(|c| *c != 0))
                    .unwrap_or(0)
            })
        };
        self.loaded.push((i, c));
        c
    }

    fn blank(&mut self, conn: &impl Connection) -> u32 {
        use x11rb::protocol::xproto::ConnectionExt as _;
        if let Some(b) = self.blank {
            return b;
        }
        let make = || -> Option<u32> {
            let root = conn.setup().roots.first()?.root;
            let pixmap = conn.generate_id().ok()?;
            conn.create_pixmap(1, pixmap, root, 1, 1).ok()?;
            let cursor = conn.generate_id().ok()?;
            conn.create_cursor(cursor, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0)
                .ok()?;
            conn.free_pixmap(pixmap).ok()?;
            Some(cursor)
        };
        let b = make().unwrap_or(0);
        self.blank = Some(b);
        b
    }
}
