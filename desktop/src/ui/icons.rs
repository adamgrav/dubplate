use rune::Icon;

macro_rules! glyph{
    ($name:ident,$path:literal)=>{
        pub static $name:Icon=Icon{name:stringify!($name),view:24.,body:concat!(r#"<path stroke="currentColor" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d=""#,$path,r#""/>"#)};
    }
}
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
