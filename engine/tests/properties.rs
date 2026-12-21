//! Small, deterministic generators run with the normal engine suite.
use dubplate_engine::{
    edit::{self, History},
    media::{self, Tags, Track},
    template::Template,
    tools::Cancel,
};
use std::{path::Path, sync::OnceLock};
use tear_pbt::prelude::*;

fn track(id: usize) -> Track {
    static BASE: OnceLock<Track> = OnceLock::new();
    let mut t = BASE
        .get_or_init(|| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac");
            media::read(&path, &Cancel::default()).unwrap()
        })
        .clone();
    t.path = format!("source-{id}.flac").into();
    t
}

#[derive(Clone, Debug, Arbitrary)]
struct Typing {
    #[arbitrary(with = gens::vec(gens::u8_range(0..=4), 1..=8))]
    original: Vec<u8>,
    #[arbitrary(with = gens::vec(gens::u8_range(0..=4), 1..=12))]
    typed: Vec<u8>,
}

#[tear_pbt::test(seed = 41, runs = 128)]
fn typing_is_one_undo_step(case: Typing) {
    let tracks: Vec<_> = case
        .original
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut t = track(i);
            t.tags.insert("TITLE".into(), vec![v.to_string()]);
            t
        })
        .collect();
    let mut h = History::default();
    for v in &case.typed {
        h.edit(&tracks, Some("TITLE"), |_, t, p| {
            p.put(&t.tags, "TITLE", vec![v.to_string()])
        })
        .unwrap();
    }
    let final_value = case.typed.last().unwrap();
    let changed = case.original.iter().filter(|x| *x != final_value).count();
    prop_assert_eq!(h.pending().len(), changed);
    prop_assert_eq!(h.can_undo(), changed > 0);
    let after = h.pending().clone();
    h.undo();
    prop_assert!(h.pending().is_empty());
    prop_assert!(!h.can_undo());
    h.redo();
    prop_assert_eq!(h.pending(), &after);
}

#[derive(Clone, Debug, Arbitrary)]
struct Discs {
    #[arbitrary(with = gens::vec(gens::u8_range(0..=5), 1..=30))]
    groups: Vec<u8>,
    first: u16,
    #[arbitrary(with = gens::u8_range(0..=5))]
    padding: u8,
}

#[tear_pbt::test(seed = 42, runs = 96)]
fn numbering_restarts_per_album_and_disc(case: Discs) {
    let rows: Vec<_> = case
        .groups
        .iter()
        .enumerate()
        .map(|(i, group)| {
            let mut t = track(i);
            t.tags.insert("ALBUM".into(), vec![(group / 3).to_string()]);
            // Different containers on the same disc can preserve different padding.
            let width = i % 3 + 1;
            t.tags.insert(
                "DISCNUMBER".into(),
                vec![format!("{:0width$}", group % 3 + 1)],
            );
            t
        })
        .collect();
    let first = case.first as usize;
    let width = case.padding as usize;
    let count = |ids: &[u8], group: &u8| ids.iter().filter(|g| *g == group).count();
    let numbers = edit::number(&rows, case.first, width);
    if first == 0
        || case
            .groups
            .iter()
            .any(|g| first + count(&case.groups, g) > 65536)
    {
        prop_assert!(numbers.is_err());
        return;
    }
    let numbers = numbers.unwrap();
    prop_assert_eq!(numbers.len(), rows.len());
    for (i, g) in case.groups.iter().enumerate() {
        let n = first + count(&case.groups[..i], g);
        let last = first + count(&case.groups, g) - 1;
        prop_assert_eq!(&numbers[i]["TRACKNUMBER"], &vec![format!("{n:0width$}")]);
        prop_assert_eq!(&numbers[i]["TRACKTOTAL"], &vec![last.to_string()]);
    }
}

#[tear_pbt::test(seed = 43, runs = 96)]
fn filename_fields_cannot_introduce_directories(input: String, n: u16) {
    let mut t = track(0);
    let n = n.max(1);
    t.tags.insert("TITLE".into(), vec![format!("A{input}Z")]);
    t.tags.insert("TRACKNUMBER".into(), vec![n.to_string()]);
    let template = Template::parse("Disc 1/{track:02} - {title}").unwrap();
    let rendered = template.render(&t, "flac");
    if t.get("TITLE").len() < 220 {
        prop_assert!(rendered.is_ok());
    }
    if let Ok(path) = rendered {
        prop_assert_eq!(path.parent(), Some(Path::new("Disc 1")));
        prop_assert!(edit::check_relative(&path).is_ok());
        t.path = path;
        let tags = template.extract(&t).unwrap();
        prop_assert_eq!(&tags["TRACKNUMBER"], &vec![format!("{n:02}")]);
        t.tags = tags;
        prop_assert_eq!(template.render(&t, "flac").unwrap(), t.path);
    }
}

#[tear_pbt::test(seed = 44, runs = 128)]
fn safe_copy_preserves_lists_and_prose(a: String, b: String) {
    let mut row = Tags::new();
    row.insert("TITLE".into(), vec![format!("A{a}; {b}Z")]);
    row.insert("ARTIST".into(), vec![format!("A{a}Z"), format!("B{b}Z")]);
    let keys: Vec<String> = vec!["TITLE".into(), "ARTIST".into()];
    let cells = keys
        .iter()
        .map(|key| edit::table_cell(&row, key))
        .collect::<anyhow::Result<Vec<_>>>();
    if let Ok(cells) = cells {
        let data = cells.join("\t");
        prop_assert_eq!(edit::table(&data, &keys, 1).unwrap(), vec![row]);
    }
}
