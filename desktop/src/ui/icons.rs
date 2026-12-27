use rune::Icon;

// Two concentric grooves, each with a pair of aligned 32° gaps.
pub static GROOVES: Icon = Icon {
    name: "dubplate-grooves",
    view: 688.,
    body: r#"<path stroke="currentColor" fill="none" stroke-width="47" stroke-linecap="butt"
        d="M484.271 208.542 A195 195 0 0 1 296.825 533.208
           M203.729 479.458 A195 195 0 0 1 391.175 154.792
           M563.399 132.129 A305 305 0 0 1 270.214 639.940
           M124.601 555.871 A305 305 0 0 1 417.786 48.060"/>
        <circle cx="344" cy="344" r="58" fill="currentColor"/>"#,
};

macro_rules! glyph{
    ($name:ident,$path:literal)=>{
        pub static $name:Icon=Icon{name:stringify!($name),view:24.,body:concat!(r#"<path stroke="currentColor" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d=""#,$path,r#""/>"#)};
    }
}
glyph!(CHEVRON_DOWN, "M5 9L12 16L19 9");
glyph!(
    FOLDER,
    "M2 6Q2 4 4 4H10L12 7H20Q22 7 22 9V18Q22 20 20 20H4Q2 20 2 18ZM2 10H22"
);
glyph!(
    SIDE,
    "M5 4H19Q21 4 21 6V18Q21 20 19 20H5Q3 20 3 18V6Q3 4 5 4ZM9 4V20"
);
glyph!(
    INFO,
    "M5 4H19Q21 4 21 6V18Q21 20 19 20H5Q3 20 3 18V6Q3 4 5 4ZM15 4V20"
);
glyph!(
    SETTINGS,
    "M4 6H8M12 6H20M8 4H12V8H8ZM4 12H14M18 12H20M14 10H18V14H14ZM4 18H6M10 18H20M6 16H10V20H6Z"
);
glyph!(
    DISC,
    "M12 2A10 10 0 1 1 11.99 2ZM12 10A2 2 0 1 1 11.99 10ZM5.5 12Q6 6 12 5.5M18.5 12Q18 18 12 18.5"
);
glyph!(COLUMNS_ICON, "M3 5H21V19H3ZM9 5V19M15 5V19");
glyph!(REVEAL, "M10 4H4V20H20V14M13 3H21V11M21 3L10 14");
glyph!(ZOOM, "M10 3A7 7 0 1 1 9.99 3ZM15 15L21 21M6 10H14M10 6V14");
glyph!(LEFT, "M15 5L8 12L15 19");
glyph!(RIGHT, "M9 5L16 12L9 19");
glyph!(EXPORT, "M4 13V20H20V13M12 16V3M7 8L12 3L17 8");

glyph!(CLEAR, "M7 7L17 17M7 17L17 7");
glyph!(UNDO, "M9 5L4 10L9 15M4 10H14Q21 10 20 19");
glyph!(REDO, "M15 5L20 10L15 15M20 10H10Q3 10 4 19");

pub static PLAY: Icon = Icon {
    name: "play",
    view: 24.,
    body: r#"<path fill="currentColor" d="M6 3L21 12L6 21Z"/>"#,
};
glyph!(PAUSE, "M8 5V19M16 5V19");
glyph!(STOP, "M5 5H19V19H5Z");
glyph!(
    LOOP,
    "M3 11V9Q3 6 6 6H20L16 2M20 6L16 10M21 13V15Q21 18 18 18H4L8 22M4 18L8 14"
);
glyph!(
    VOLUME,
    "M3 9H7L13 4V20L7 15H3ZM16 8Q20 12 16 16M19 5Q25 12 19 19"
);

glyph!(HISTORY, "M3 5V11H9M3 11A9 9 0 1 1 5 18M12 7V12L16 14");

glyph!(UP, "M5 11L12 4L19 11M12 4V20");
glyph!(
    STAR,
    "M12 2L15.1 8.5L22 9.5L17 14.5L18.3 21.5L12 18.2L5.7 21.5L7 14.5L2 9.5L8.9 8.5Z"
);
glyph!(
    OPEN_FOLDER,
    "M2 6Q2 4 4 4H10L12 7H20Q22 7 22 9V18Q22 20 20 20H4Q2 20 2 18ZM9 14H15M12 11V17"
);
glyph!(FOLDER_LIST, "M3 5H8L10 7H21V18H3ZM3 10H21M5 21H19");
glyph!(
    NOTE,
    "M9 17V6L20 3V15M9 9L20 6M9 17Q9 20 6 21Q2 21 2 18Q2 15 6 15Q9 15 9 17ZM20 15Q20 18 17 19Q13 19 13 16Q13 13 17 13Q20 13 20 15Z"
);

glyph!(TICK, "M4 13L9 18L20 6");
glyph!(DOWNLOAD, "M12 3V15M7 10L12 15L17 10M4 20H20");
glyph!(ALERT, "M12 3L22 20H2ZM12 10V14M12 17V17.2");
