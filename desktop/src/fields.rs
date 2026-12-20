//! Descriptive names are an index into real tag keys. A typed custom
//! name is never silently replaced by the closest suggestion.
use crate::{
    State,
    editor::{BASIC, Editor},
};
use dubplate_engine::edit;
use rune::{Key, KeyEvent, TextEdit, Tx};

const SUGGESTIONS: &[(&str, &str)] = &[
    ("ORIGINALDATE", "Original date"),
    ("RELEASEDATE", "Release date"),
    ("LANGUAGE", "Language"),
    ("MEDIA", "Media"),
    ("ORGANIZATION", "Organization"),
    ("PUBLISHER", "Publisher"),
    ("BARCODE", "Barcode"),
    ("COUNTRY", "Country"),
    ("RELEASE TYPE", "Release type"),
    ("RETAIL DATE", "Retail date"),
    ("RIP DATE", "Rip date"),
    ("CONDUCTOR", "Conductor"),
    ("PERFORMER", "Performer"),
    ("PRODUCER", "Producer"),
    ("REMIXER", "Remixer"),
    ("LYRICIST", "Lyricist"),
    ("ARRANGER", "Arranger"),
    ("ENGINEER", "Engineer"),
    ("MIXER", "Mixer"),
    ("MASTERING", "Mastering"),
    ("SUBTITLE", "Subtitle"),
    ("DISCSUBTITLE", "Disc subtitle"),
    ("GROUPING", "Grouping"),
    ("MOOD", "Mood"),
    ("STYLE", "Style"),
    ("COMPOSERSORT", "Composer sort"),
    ("ARTISTS", "Artists"),
    ("ALBUMARTISTS", "Album artists"),
    ("LICENSE", "License"),
    ("WORK", "Work"),
    ("MOVEMENT", "Movement"),
    ("LOCATION", "Location"),
];
#[derive(Default)]
pub struct Picker {
    pub open: bool,
    pub cursor: Option<usize>,
}
fn normalize(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
impl Editor {
    pub fn suggestions(&self) -> Vec<(&'static str, &'static str)> {
        let needle = normalize(&self.custom_key.text);
        let mut rows = BASIC
            .iter()
            .chain(SUGGESTIONS)
            .copied()
            .filter(|(key, title)| {
                needle.is_empty()
                    || normalize(title).contains(&needle)
                    || normalize(key).contains(&needle)
            })
            .collect::<Vec<_>>();
        rows.sort_by_cached_key(|(key, title)| {
            let rank = if needle.is_empty()
                || normalize(key) == needle
                || normalize(title) == needle
            {
                0
            } else if normalize(title).starts_with(&needle) || normalize(key).starts_with(&needle) {
                1
            } else {
                2
            };
            (rank, *title)
        });
        rows
    }
    pub fn proposed_field(&self) -> (String, Vec<String>) {
        let key = self.custom_key.text.trim().to_ascii_uppercase();
        let values = edit::field_values(&key, &self.custom_value.text);
        (key, values)
    }
}
impl State {
    pub fn choose_field(&mut self, key: &str, tx: &mut Tx) {
        self.editor.custom_key = TextEdit::new(key);
        self.editor.picker = Picker::default();
        tx.focus("extra-value", true);
        tx.instant();
    }
    pub fn picker_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if matches!(
            ev.key,
            Key::Text(_) | Key::Backspace | Key::Delete | Key::Command('v' | 'x')
        ) {
            self.editor.picker = Picker {
                open: true,
                cursor: None,
            };
            tx.scroll_to_instant("field-options", 0., 0.);
            return false;
        }
        if ev.mods != rune::Mods::NONE {
            return false;
        }
        let e = &mut self.editor;
        match ev.key {
            Key::Down | Key::Up => {
                let rows = e.suggestions();
                let n = rows.len();
                e.picker.open = true;
                if n > 0 {
                    let i = match (ev.key == Key::Down, e.picker.cursor) {
                        (true, Some(i)) => (i + 1) % n,
                        (true, None) => 0,
                        (false, Some(i)) if i > 0 => i - 1,
                        _ => n - 1,
                    };
                    e.picker.cursor = Some(i);
                    tx.scroll_into_view(format!("suggest-{}", rows[i].0));
                }
            }
            Key::Escape if e.picker.open => e.picker = Picker::default(),
            Key::Enter => {
                if e.picker.open
                    && let Some(i) = e.picker.cursor
                    && let Some(&(key, _)) = e.suggestions().get(i)
                {
                    self.choose_field(key, tx);
                } else if !e.custom_key.text.trim().is_empty() {
                    let key = e.custom_key.text.trim().to_ascii_uppercase();
                    self.choose_field(&key, tx);
                }
            }
            _ => return false,
        }
        tx.instant();
        true
    }
    pub fn add_custom(&mut self, tx: &mut Tx) {
        let (key, values) = self.editor.proposed_field();
        if key.is_empty() || values.is_empty() {
            return;
        }
        if let Err(e) = self.editor.rules.check(&key, &values) {
            self.status = e.to_string();
            return;
        }
        let ids = self.library.chosen();
        match self.apply_group(&ids, |_, t, p| p.put(&t.tags, &key, values.clone())) {
            Ok(()) => {
                self.editor.custom_key = TextEdit::new("");
                self.editor.custom_value = TextEdit::new("");
                self.editor.picker = Default::default();
                self.status = format!("{key} set on {} selected", ids.len());
                tx.blur();
                tx.scroll_into_view(format!("tag-{key}"));
                tx.instant();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
}
