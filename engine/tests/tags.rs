//! Edits must replace every form in which a reader finds the previous value.
use anyhow::Result;
use dubplate_engine::{
    edit::Patch,
    media::{self, Track},
    tag,
    tools::{self, Cancel},
};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples")
}
fn tag_size(mp3: &[u8]) -> usize {
    10 + mp3[6..10].iter().fold(0, |n, b| (n << 7) | *b as usize)
}
/// The demo MP3 with its tag replaced by these frames.
fn mp3(dir: &Path, version: u8, frames: &[(&str, Vec<u8>)]) -> Result<PathBuf> {
    let source = std::fs::read(samples().join("04.mp3"))?;
    let mut body = vec![];
    for (id, data) in frames {
        body.extend(id.as_bytes());
        body.extend([0, 0, 0, u8::try_from(data.len())?, 0, 0]);
        body.extend(data);
    }
    let mut bytes = b"ID3".to_vec();
    bytes.extend([version, 0, 0, 0, 0]);
    bytes.extend([(body.len() >> 7) as u8, (body.len() & 127) as u8]);
    bytes.extend(&body);
    bytes.extend(&source[tag_size(&source)..]);
    let path = dir.join("tagged.mp3");
    std::fs::write(&path, bytes)?;
    Ok(path)
}
fn text(value: &str) -> Vec<u8> {
    [b"\0", value.as_bytes()].concat()
}
fn edit(t: &Track, dir: &Path, changes: &[(&str, &[&str])]) -> Result<NamedTempFile> {
    let mut patch = Patch::default();
    for (key, values) in changes {
        let values = values.iter().map(|v| v.to_string()).collect();
        patch.put(&t.tags, key, values)?;
    }
    tag::prepare(t, &patch, dir, &Cancel::default())
}
/// Occurrences in an ID3 tag as either text encoding, or anywhere in an M4A.
fn count(path: &Path, needle: &str) -> Result<usize> {
    let wide: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut bytes = std::fs::read(path)?;
    if bytes.starts_with(b"ID3") {
        bytes.truncate(tag_size(&bytes));
    }
    let find = |n: &[u8]| bytes.windows(n.len()).filter(|w| *w == n).count();
    Ok(find(needle.as_bytes()) + find(&wide))
}

#[test]
fn every_standard_mp3_frame_is_replaced_or_removed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let frames: Vec<_> = "TIT1 GRP1 TSST TOAL TOPE TOLY TSOC TEXT TRSN TRSO MVNM TOWN TLEN TOFN \
        TKEY TDES TCAT TGID TKWD TLAN WOAF WOAS WCOM WCOP WOAR WORS WPAY WPUB WFED"
        .split_whitespace()
        .map(|id| {
            let value = format!("Old {id}");
            let data = if id.starts_with('W') {
                value.into_bytes()
            } else {
                text(&value)
            };
            (id, data)
        })
        .collect();
    for version in [3, 4] {
        let path = mp3(dir.path(), version, &frames)?;
        let t = media::read(&path, &cancel)?;
        assert_eq!(t.tags.len(), frames.len(), "{:?}", t.tags);
        assert_eq!(t.get("COMPOSERSORT"), "Old TSOC");
        for values in [&["New"][..], &[]] {
            let changes: Vec<_> = t.tags.keys().map(|k| (k.as_str(), values)).collect();
            let copy = edit(&t, dir.path(), &changes)?;
            assert_eq!(count(copy.path(), "Old ")?, 0);
            for (id, _) in &frames {
                assert_eq!(count(copy.path(), id)?, values.len(), "{id}");
            }
            assert_eq!(count(copy.path(), "TXXX")?, 0);
        }
    }
    Ok(())
}

#[test]
fn an_edit_repairs_a_frame_left_beside_its_custom_field() -> Result<()> {
    let dir = tempfile::tempdir()?;
    // Versions up to 0.3.0 saved the new value like this.
    let path = mp3(
        dir.path(),
        4,
        &[("TIT1", text("Old")), ("TXXX", text("GROUPING\0Newer"))],
    )?;
    let t = media::read(&path, &Cancel::default())?;
    assert_eq!(t.tags["GROUPING"], ["Newer"]);
    let copy = edit(&t, dir.path(), &[("GROUPING", &["Last"])])?;
    assert_eq!(count(copy.path(), "TXXX")? + count(copy.path(), "Old")?, 0);
    assert_eq!(count(copy.path(), "TIT1")?, 1);
    Ok(())
}

#[test]
fn shared_mp3_frames_keep_their_other_values() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let recording = "http://musicbrainz.org\0old-id";
    for version in [3, 4] {
        let people = if version == 3 { "IPLS" } else { "TIPL" };
        let path = mp3(
            dir.path(),
            version,
            &[
                (people, text("producer\0Old One\0tape op\0Kept\0mix\0Mixer")),
                ("MVIN", text("2/4")),
                ("USLT", text("fraNote\0Old words")),
                ("UFID", recording.into()),
                ("UFID", b"elsewhere\0kept-id".to_vec()),
                ("TXXX", text("MusicBrainz Album Id\0old-album")),
            ],
        )?;
        let t = media::read(&path, &cancel)?;
        assert_eq!(t.get("PRODUCER"), "Old One");
        assert_eq!(t.get("MOVEMENTTOTAL"), "4");
        assert!(!t.tags.contains_key("MUSICBRAINZ ALBUM ID"));
        let copy = edit(
            &t,
            dir.path(),
            &[
                ("PRODUCER", &["New"]),
                ("MOVEMENT", &["3"]),
                ("UNSYNCEDLYRICS", &["Words"]),
                ("MUSICBRAINZ_TRACKID", &["new-id"]),
                ("MUSICBRAINZ_ALBUMID", &["new-album"]),
            ],
        )?;
        for old in ["Old", "old-", "eng"] {
            assert_eq!(count(copy.path(), old)?, 0, "{old}");
        }
        for kept in [
            "tape op",
            "Kept",
            "Mixer",
            "3/4",
            "fra",
            "Note",
            "kept-id",
            "MusicBrainz Album Id",
        ] {
            assert_eq!(count(copy.path(), kept)?, 1, "{kept}");
        }
        let t = media::read(copy.path(), &cancel)?;
        let clear: Vec<_> = t.tags.keys().map(|k| (k.as_str(), &[][..])).collect();
        let empty = edit(&t, dir.path(), &clear)?;
        assert_eq!(count(empty.path(), "Kept")?, 1);
        assert_eq!(count(empty.path(), "MVIN")?, 0);
    }
    Ok(())
}

#[test]
fn m4a_grouping_and_identifiers_are_replaced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let path = dir.path().join("grouped.m4a");
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &samples().join("03.m4a"))?;
    cmd.args([
        "-map",
        "0:a:0",
        "-c",
        "copy",
        "-metadata",
        "grouping=Old Group",
    ])
    .arg(&path);
    tools::output(&mut cmd, &cancel, 1024)?;
    let t = media::read(&path, &cancel)?;
    assert_eq!(t.get("GROUPING"), "Old Group");
    let copy = edit(
        &t,
        dir.path(),
        &[("GROUPING", &["New"]), ("MUSICBRAINZ_ALBUMID", &["old-id"])],
    )?;
    assert_eq!(count(copy.path(), "Old Group")?, 0);
    assert_eq!(
        media::probe(copy.path(), &cancel)?.format.tags["grouping"],
        "New"
    );
    assert_eq!(count(copy.path(), "MusicBrainz Album Id")?, 1);
    let t = media::read(copy.path(), &cancel)?;
    let copy = edit(
        &t,
        dir.path(),
        &[("GROUPING", &[]), ("MUSICBRAINZ_ALBUMID", &["new"])],
    )?;
    assert_eq!(count(copy.path(), "old-id")?, 0);
    assert!(
        !media::probe(copy.path(), &cancel)?
            .format
            .tags
            .contains_key("grouping")
    );
    Ok(())
}

#[test]
fn numeric_mp3_genres_are_named() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    for (version, stored, names) in [
        (3, "(17)", &["Rock"][..]),
        (3, "17", &["Rock"]),
        (3, "(17)Rock", &["Rock"]),
        (3, "(4)Eurodisco", &["Disco", "Eurodisco"]),
        (3, "(17)(RX)", &["Rock", "Remix"]),
        (3, "(17)((Live)", &["Rock", "(Live)"]),
        (4, "17\08\0Own", &["Rock", "Jazz", "Own"]),
        (4, "(Live) Rock", &["(Live) Rock"]),
        (4, "(255)", &["(255)"]),
        (4, "1987", &["1987"]),
    ] {
        let path = mp3(dir.path(), version, &[("TCON", text(stored))])?;
        let t = media::read(&path, &cancel)?;
        assert_eq!(t.tags["GENRE"], names, "{stored}");
        // Other edits leave the stored form alone.
        let copy = edit(&t, dir.path(), &[("TITLE", &["New"])])?;
        assert_eq!(count(copy.path(), stored)?, 1);
    }
    let path = mp3(dir.path(), 4, &[("TCON", text("Pop"))])?;
    let t = media::read(&path, &cancel)?;
    let copy = edit(&t, dir.path(), &[("GENRE", &["(17)"])])?;
    assert_eq!(media::read(copy.path(), &cancel)?.tags["GENRE"], ["Rock"]);
    Ok(())
}
