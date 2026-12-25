//! Stroke icons (24-unit grid, currentColor) for the toolbar and tool rail.

use rune::Icon;

use crate::Tool;

/// A tool's icon (the tool rail and the editing tool bar).
pub fn tool_icon(t: Tool) -> &'static Icon {
    match t {
        Tool::Select => &SELECT,
        Tool::Pan => &PAN,
        Tool::Crop => &CROP,
        Tool::RemoveBg => &ERASE_BG,
        Tool::Wand => &WAND,
        Tool::Adjust => &ADJUST,
        Tool::Halftone => &HALFTONE,
        Tool::Text => &TEXT,
        Tool::Eyedropper => &DROPPER,
    }
}

macro_rules! icon {
    ($id:ident, $name:literal, $body:literal) => {
        pub static $id: Icon = Icon {
            name: $name,
            view: 24.0,
            body: $body,
        };
    };
}

icon!(
    SHIRT,
    "odtf-shirt",
    r#"<path d="M8 3L3 6l2 4 2-1v12h10V9l2 1 2-4-5-3a4 4 0 01-8 0z" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linejoin="round"/>"#
);
icon!(
    ADD,
    "odtf-add",
    r#"<path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    UNDO,
    "odtf-undo",
    r#"<path d="M9 14L4 9l5-5M4 9h11a5 5 0 010 10h-3" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    REDO,
    "odtf-redo",
    r#"<path d="M15 14l5-5-5-5M20 9H9a5 5 0 000 10h3" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    PAUSE,
    "odtf-pause",
    r#"<path d="M8 5v14M16 5v14" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    PLAY,
    "odtf-play",
    r#"<path d="M7 5l12 7-12 7z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/>"#
);
icon!(
    DUPLICATE,
    "odtf-duplicate",
    r#"<rect x="8" y="8" width="12" height="12" rx="2" stroke="currentColor" stroke-width="2" fill="none"/><path d="M16 8V6a2 2 0 00-2-2H6a2 2 0 00-2 2v8a2 2 0 002 2h2" stroke="currentColor" stroke-width="2" fill="none"/>"#
);
icon!(
    TRASH,
    "odtf-trash",
    r#"<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    NEST,
    "odtf-nest",
    r#"<rect x="3" y="3" width="8" height="8" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="13" y="3" width="8" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="13" y="10" width="8" height="11" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="3" y="13" width="8" height="8" rx="1" stroke="currentColor" stroke-width="2" fill="none"/>"#
);
icon!(
    COPIES,
    "odtf-copies",
    r#"<rect x="3" y="7" width="11" height="11" rx="1.5" stroke="currentColor" stroke-width="2" fill="none"/><path d="M8 4h11a1.5 1.5 0 011.5 1.5V16" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/><path d="M8.5 10v5M6 12.5h5" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#
);
icon!(
    STEP_REPEAT,
    "odtf-step-repeat",
    r#"<rect x="3" y="3" width="5" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="10" y="3" width="5" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="17" y="3" width="4" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="3" y="10" width="5" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="10" y="10" width="5" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="17" y="10" width="4" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="3" y="17" width="5" height="4" rx="1" stroke="currentColor" stroke-width="2" fill="none"/><rect x="10" y="17" width="5" height="4" rx="1" stroke="currentColor" stroke-width="2" fill="none"/>"#
);
icon!(
    NEST_SHAPES,
    "odtf-nest-shapes",
    r#"<path d="M3 3h6v12h8v6H3z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/><path d="M12 3h9v15h-2V6h-7z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/>"#
);

// Tool rail
icon!(
    SELECT,
    "odtf-select",
    r#"<path d="M5 3l14 8-6 2-2 6z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/>"#
);
icon!(
    PAN,
    "odtf-pan",
    r#"<path d="M7 11V6a1.5 1.5 0 013 0v4M10 10V4.5a1.5 1.5 0 013 0V10M13 10V5.5a1.5 1.5 0 013 0V11M16 11V8a1.5 1.5 0 013 0v6a7 7 0 01-7 7h-1a7 7 0 01-6-3l-2.5-4a1.5 1.5 0 012.5-1.5L7 14" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    CROP,
    "odtf-crop",
    r#"<path d="M6 2v16h16M2 6h16v16" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ERASE_BG,
    "odtf-erase-bg",
    r#"<path d="M15 4l5 5-9 9H6v-5zM4 21h16" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    WAND,
    "odtf-wand",
    r#"<path d="M4 20L16 8M15 3v3M19 7h3M18 4l2-2M12 4l1 1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    ADJUST,
    "odtf-adjust",
    r#"<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/><circle cx="16" cy="6" r="2" stroke="currentColor" stroke-width="2" fill="none"/><circle cx="10" cy="12" r="2" stroke="currentColor" stroke-width="2" fill="none"/><circle cx="18" cy="18" r="2" stroke="currentColor" stroke-width="2" fill="none"/>"#
);
icon!(
    HALFTONE,
    "odtf-halftone",
    r#"<circle cx="5" cy="5" r="2.2" fill="currentColor"/><circle cx="12" cy="5" r="1.6" fill="currentColor"/><circle cx="19" cy="5" r="1" fill="currentColor"/><circle cx="5" cy="12" r="1.6" fill="currentColor"/><circle cx="12" cy="12" r="1.1" fill="currentColor"/><circle cx="19" cy="12" r=".6" fill="currentColor"/><circle cx="5" cy="19" r="1" fill="currentColor"/><circle cx="12" cy="19" r=".6" fill="currentColor"/>"#
);
icon!(
    TEXT,
    "odtf-text",
    r#"<path d="M5 5h14M12 5v14M9 19h6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    DROPPER,
    "odtf-dropper",
    r#"<path d="M14 4l6 6-2 2-6-6zM13 7L4 16v4h4l9-9" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    CHEVRON,
    "odtf-chevron",
    r#"<path d="M6 9l6 6 6-6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    CHEVRON_RIGHT,
    "odtf-chevron-right",
    r#"<path d="M9 6l6 6-6 6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);

// Arrange: align, distribute, stacking order
icon!(
    ALIGN_LEFT,
    "odtf-align-left",
    r#"<path d="M4 3v18" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="8" y="5" width="12" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="8" y="14" width="7" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ALIGN_HCENTER,
    "odtf-align-hcenter",
    r#"<path d="M12 2v3M12 10v4M12 19v3" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="5" y="5" width="14" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="7.5" y="14" width="9" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ALIGN_RIGHT,
    "odtf-align-right",
    r#"<path d="M20 3v18" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="4" y="5" width="12" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="9" y="14" width="7" height="5" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ALIGN_TOP,
    "odtf-align-top",
    r#"<path d="M3 4h18" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="5" y="8" width="5" height="12" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="14" y="8" width="5" height="7" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ALIGN_VMIDDLE,
    "odtf-align-vmiddle",
    r#"<path d="M2 12h3M10 12h4M19 12h3" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="5" y="5" width="5" height="14" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="14" y="7.5" width="5" height="9" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ALIGN_BOTTOM,
    "odtf-align-bottom",
    r#"<path d="M3 20h18" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="5" y="4" width="5" height="12" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="14" y="9" width="5" height="7" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    DIST_H,
    "odtf-distribute-h",
    r#"<path d="M4 3v18M20 3v18" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="9" y="7" width="6" height="10" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    DIST_V,
    "odtf-distribute-v",
    r#"<path d="M3 4h18M3 20h18" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><rect x="7" y="9" width="10" height="6" rx="1" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ROTATE_CW,
    "odtf-rotate-cw",
    r#"<path d="M20 12a8 8 0 1 1-2.34-5.66L20 8.5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M20 3.5v5h-5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    FLIP_H,
    "odtf-flip-h",
    r#"<path d="M9 7l-5 5 5 5z" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M15 7l5 5-5 5z" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M12 3v2M12 9.5v2M12 16v2M12 20.5v.5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    FLIP_V,
    "odtf-flip-v",
    r#"<path d="M7 9l5-5 5 5z" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M7 15l5 5 5-5z" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M3 12h2M9.5 12h2M16 12h2M20.5 12h.5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    INVERT,
    "odtf-invert",
    r#"<circle cx="12" cy="12" r="8.5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M12 3.5a8.5 8.5 0 010 17z" fill="currentColor"/>"#
);
icon!(
    BRING_FORWARD,
    "odtf-bring-forward",
    r#"<path d="M12 13V3M8 7l4-4 4 4" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M4 16l8 4.5 8-4.5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    SEND_BACKWARD,
    "odtf-send-backward",
    r#"<path d="M12 3v10M8 9l4 4 4-4" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M4 16l8 4.5 8-4.5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ZOOM_IN,
    "odtf-zoom-in",
    r#"<circle cx="11" cy="11" r="7" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M20 20l-4-4M8 11h6M11 8v6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    ZOOM_OUT,
    "odtf-zoom-out",
    r#"<circle cx="11" cy="11" r="7" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M20 20l-4-4M8 11h6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    FIT,
    "odtf-fit",
    r#"<path d="M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);

icon!(
    LINK,
    "odtf-link",
    r#"<path d="M10 13a5 5 0 007.07 0l2.83-2.83a5 5 0 00-7.07-7.07L11.5 4.43M14 11a5 5 0 00-7.07 0L4.1 13.83a5 5 0 007.07 7.07l1.33-1.33" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    UNLINK,
    "odtf-unlink",
    r#"<path d="M15.5 13.5l4.4-3.33a5 5 0 00-7.07-7.07L10.5 5.5M8.5 10.5L4.1 13.83a5 5 0 007.07 7.07l2.33-2.4M4 4l16 16" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    SWAP,
    "odtf-swap",
    r#"<path d="M4 8h14l-3-3M20 16H6l3 3" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    TEXT_LEFT,
    "odtf-text-left",
    r#"<path d="M4 6h16M4 10h10M4 14h16M4 18h10" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    TEXT_CENTER,
    "odtf-text-center",
    r#"<path d="M4 6h16M7 10h10M4 14h16M7 18h10" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    TEXT_RIGHT,
    "odtf-text-right",
    r#"<path d="M4 6h16M10 10h10M4 14h16M10 18h10" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    STOP,
    "odtf-stop",
    r#"<rect x="6.5" y="6.5" width="11" height="11" rx="2" stroke="currentColor" stroke-width="2" fill="none"/>"#
);
icon!(
    WARN,
    "odtf-warn",
    r#"<path d="M12 4l9 16H3L12 4z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/><path d="M12 10v4M12 17.5v.01" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#
);
icon!(
    CHECK,
    "odtf-check",
    r#"<path d="M5 12.5l4.5 4.5L19 7.5" stroke="currentColor" stroke-width="2.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    FEED_BACK,
    "odtf-feed-back",
    r#"<path d="M12 19V5M6 11l6-6 6 6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    FEED_FWD,
    "odtf-feed-fwd",
    r#"<path d="M12 5v14M6 13l6 6 6-6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    LEFT,
    "odtf-left",
    r#"<path d="M19 12H5M11 6l-6 6 6 6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    RIGHT,
    "odtf-right",
    r#"<path d="M5 12h14M13 6l6 6-6 6" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    DROP,
    "odtf-drop",
    r#"<path d="M12 3.5c-3 4-5.5 7-5.5 10.2a5.5 5.5 0 0011 0C17.5 10.5 15 7.5 12 3.5z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/>"#
);
icon!(
    QUEUE,
    "odtf-queue",
    r#"<path d="M4 6h16M4 12h16M4 18h10" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
icon!(
    CLOSE,
    "odtf-close",
    r#"<path d="M6 6l12 12M18 6L6 18" stroke="currentColor" stroke-width="2.4" fill="none" stroke-linecap="round"/>"#
);
icon!(
    PRINT,
    "odtf-print",
    r#"<path d="M6 9V4h12v5M6 18H4v-7h16v7h-2M8 14h8v6H8z" stroke="currentColor" stroke-width="2" fill="none" stroke-linejoin="round"/>"#
);
icon!(
    GRIP,
    "odtf-grip",
    r#"<path d="M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01" stroke="currentColor" stroke-width="3" fill="none" stroke-linecap="round"/>"#
);
icon!(
    CHEVRON_UP,
    "odtf-chevron-up",
    r#"<path d="M6 15l6-6 6 6" stroke="currentColor" stroke-width="2.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);

// ── Knockout panel ──────────────────────────────────────────────────

icon!(
    PICTURE,
    "odtf-picture",
    r#"<rect x="3" y="4" width="18" height="16" rx="2.5" stroke="currentColor" stroke-width="1.6" fill="none"/><circle cx="9" cy="10" r="1.8" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M4 18l5-5 4 4 3-3 4 4" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linejoin="round"/>"#
);
icon!(
    INFO,
    "odtf-info",
    r#"<circle cx="12" cy="12" r="9" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M12 11v6M12 7.5v.01" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#
);
icon!(
    HIGHLIGHT,
    "odtf-highlight",
    r#"<path d="M3 3h3M9 3h3M15 3h3M21 3v3M21 9v3M21 15v3M21 21h-3M15 21h-3M9 21h-3M3 21v-3M3 15v-3M3 9v-3" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round"/>"#
);
icon!(
    PAT_DOTS,
    "odtf-pat-dots",
    r#"<circle cx="6.5" cy="6.5" r="4.5" fill="currentColor"/><circle cx="17.5" cy="6.5" r="3.5" fill="currentColor"/><circle cx="6.5" cy="17.5" r="3.5" fill="currentColor"/><circle cx="17.5" cy="17.5" r="2.4" fill="currentColor"/>"#
);
icon!(
    PAT_LINES,
    "odtf-pat-lines",
    r#"<path d="M3 5h18" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/><path d="M3 12h18" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/><path d="M3 19h18" stroke="currentColor" stroke-width=".9" stroke-linecap="round"/>"#
);
icon!(
    PAT_GRID,
    "odtf-pat-grid",
    r#"<path d="M3 6h18M3 12h18M3 18h18M6 3v18M12 3v18M18 3v18" stroke="currentColor" stroke-width="1.4" fill="none"/>"#
);
icon!(
    PAT_ELLIPSE,
    "odtf-pat-ellipse",
    r#"<ellipse cx="6.5" cy="6.5" rx="5.5" ry="3.6" fill="currentColor"/><ellipse cx="17.5" cy="6.5" rx="4.4" ry="2.9" fill="currentColor"/><ellipse cx="6.5" cy="17.5" rx="4.4" ry="2.9" fill="currentColor"/><ellipse cx="17.5" cy="17.5" rx="3.2" ry="2.1" fill="currentColor"/>"#
);
icon!(
    PAT_DIAMOND,
    "odtf-pat-diamond",
    r#"<path d="M6.5 1l5.5 5.5-5.5 5.5L1 6.5zM17.5 2.4l4.1 4.1-4.1 4.1-4.1-4.1zM6.5 13.4l4.1 4.1-4.1 4.1-4.1-4.1zM17.5 14.6l2.9 2.9-2.9 2.9-2.9-2.9z" fill="currentColor"/>"#
);
icon!(
    PAT_SQUARE,
    "odtf-pat-square",
    r#"<path d="M2.5 2.5h8v8h-8zM14.2 3.2h6.6v6.6h-6.6zM3.2 14.2h6.6v6.6H3.2zM15 15h5v5h-5z" fill="currentColor"/>"#
);
icon!(
    PAT_CROSS,
    "odtf-pat-cross",
    r#"<path d="M6.5 1.5v10M1.5 6.5h10M17.5 2.5v8M13.5 6.5h8M6.5 13.5v8M2.5 17.5h8M17.5 14.5v6M14.5 17.5h6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#
);
icon!(
    PAT_FM,
    "odtf-pat-fm",
    r#"<circle cx="3.5" cy="5" r="1" fill="currentColor"/><circle cx="9.5" cy="2.6" r="1" fill="currentColor"/><circle cx="16.3" cy="6" r="1" fill="currentColor"/><circle cx="20.6" cy="3.4" r="1" fill="currentColor"/><circle cx="6" cy="11" r="1" fill="currentColor"/><circle cx="12.9" cy="10.3" r="1" fill="currentColor"/><circle cx="18.9" cy="12.9" r="1" fill="currentColor"/><circle cx="2.6" cy="17" r="1" fill="currentColor"/><circle cx="10.3" cy="16.3" r="1" fill="currentColor"/><circle cx="15.4" cy="19.7" r="1" fill="currentColor"/><circle cx="21.4" cy="18.9" r="1" fill="currentColor"/><circle cx="6.9" cy="21.4" r="1" fill="currentColor"/>"#
);
icon!(
    RESET,
    "odtf-reset",
    r#"<path d="M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    SPLIT,
    "odtf-split",
    r#"<rect x="3" y="4" width="18" height="16" rx="2" stroke="currentColor" stroke-width="2" fill="none"/><path d="M12 4v16" stroke="currentColor" stroke-width="2"/>"#
);
icon!(
    SPLIT_HANDLE,
    "odtf-split-handle",
    r#"<path d="M9 6l-6 6 6 6M15 6l6 6-6 6" stroke="currentColor" stroke-width="2.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);
icon!(
    DOWNLOAD,
    "odtf-download",
    r#"<path d="M12 4v11M7 10l5 5 5-5M5 19h14" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);

icon!(
    HOME_CAP,
    "odtf-home-cap",
    r#"<path d="M4 12l8-7 8 7M7 10v9h10v-9" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
);

icon!(
    CLOCK,
    "odtf-clock",
    r#"<circle cx="12" cy="12" r="8" stroke="currentColor" stroke-width="2" fill="none"/><path d="M12 8v4l3 2" stroke="currentColor" stroke-width="2" fill="none" stroke-linecap="round"/>"#
);
