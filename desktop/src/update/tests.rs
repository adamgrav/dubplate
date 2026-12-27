use super::*;
use crate::{
    State,
    update::{Phase, RELEASES, release::archive},
};
use rune::Tx;
use rune_update::{
    packaging::manifest::*,
    transport::{HttpRequest, HttpResponse, TransportError},
};
use std::{fs, io::Cursor, path::PathBuf, time::Duration};

struct Local {
    manifest: String,
    zip: Vec<u8>,
}
impl Transport for Local {
    fn get(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let data = if req.url == format!("{RELEASES}/latest/download/latest.json") {
            self.manifest.as_bytes().to_owned()
        } else {
            assert!(req.url.starts_with(&format!("{RELEASES}/download/v")));
            self.zip.clone()
        };
        Ok(HttpResponse {
            status: 200,
            headers: vec![],
            body: Box::new(Cursor::new(data)),
        })
    }
}
fn fixture(key: &Ed25519Keypair, version: &str, sequence: u64) -> Local {
    let zip = b"synthetic release".to_vec();
    let (size, checksum) = sha256_reader(&mut zip.as_slice()).unwrap();
    let input = ManifestBuildInput {
        app: "dubplate".into(),
        artifact: "desktop".into(),
        channel: "stable".into(),
        sequence,
        version: version.into(),
        rollout_percent: 100,
        required: false,
        notes: None,
        // Releases list every platform. Each copy has to pick out its own archive.
        targets: [
            (
                "windows-x86_64",
                format!("Dubplate-{version}-Windows-x64.zip"),
            ),
            (TARGET, archive(version)),
        ]
        .map(|(key, name)| TargetArtifactInput {
            target_key: key.into(),
            url: format!("{RELEASES}/download/v{version}/{name}"),
            size,
            checksum,
            patches: vec![],
        })
        .into(),
    };
    Local {
        manifest: build_and_sign_manifest(&input, Some(key.secret_key())).unwrap(),
        zip,
    }
}
fn fake_app(root: &Path, feed: Local, key: &Ed25519Keypair) -> MacPlatform {
    let bundle = root.join("Dubplate.app/Contents");
    fs::create_dir_all(bundle.join("MacOS")).unwrap();
    fs::write(
        bundle.join("Info.plist"),
        include_str!("../../../scripts/Info.plist").replace("@VERSION@", "0.1.1"),
    )
    .unwrap();
    let exe = bundle.join("MacOS/Dubplate");
    fs::write(&exe, b"original").unwrap();
    let public = data_encoding::HEXLOWER
        .decode(key.public_key_hex().as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    platform(
        &exe,
        engine(&root.join("Updates"), "0.1.1", Arc::new(feed), public),
    )
    .unwrap()
}

#[test]
fn signed_stable_releases_only() {
    let key = generate_keypair().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let check = |release| fake_app(dir.path(), release, &key).check();
    assert!(check(fixture(&key, "0.1.0", 1)).unwrap().is_none());
    assert!(check(fixture(&key, "0.1.1", 2)).unwrap().is_none());
    assert!(check(fixture(&generate_keypair().unwrap(), "0.1.2", 3)).is_err());
    let mut spoof = fixture(&key, "0.1.2", 3);
    spoof.manifest = spoof.manifest.replace("github.com", "example.org");
    assert!(check(spoof).is_err());
    let mut changed = fixture(&key, "0.1.2", 3);
    changed.manifest = changed.manifest.replace("0.1.2", "0.1.8");
    assert!(check(changed).is_err());
    assert!(
        matches!(check(fixture(&key,"0.1.2",3)).unwrap(),Some(Target::Restart(v)) if v=="0.1.2")
    );
    assert!(check(fixture(&key, "0.1.3", 2)).is_err());
}

#[test]
fn failed_downloads_never_replace_the_app() {
    let key = generate_keypair().unwrap();
    for received in [
        b"cut".to_vec(),
        b"Synthetic release".to_vec(),
        b"synthetic release".to_vec(),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut feed = fixture(&key, "0.1.2", 3);
        feed.zip = received;
        let app = fake_app(dir.path(), feed, &key);
        assert!(matches!(app.check().unwrap(), Some(Target::Restart(_))));
        assert!(app.stage(&|_, _, _| {}).is_err());
        assert!(app.install().is_err());
        assert_eq!(
            fs::read(dir.path().join("Dubplate.app/Contents/MacOS/Dubplate")).unwrap(),
            b"original"
        );
    }
}

#[test]
fn unwritable_destination_offers_manual_download() {
    let key = generate_keypair().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = fake_app(
        &dir.path().join("AppTranslocation"),
        fixture(&key, "0.1.2", 3),
        &key,
    );
    assert!(matches!(
        app.check().unwrap(),
        Some(Target::External { .. })
    ));
    assert!(app.stage(&|_, _, _| {}).is_err());
}

#[test]
fn offline_defaults_and_restart_guards() {
    let mut s = State::default();
    let mut tx = Tx::default();
    s.ephemeral = false;
    s.prefs = serde_json::from_str("{}").unwrap();
    assert!(!s.prefs.auto_download);
    s.schedule_check(&mut tx);
    assert!(s.updates.next.is_none());
    s.prefs.auto_check = true;
    s.schedule_check(&mut tx);
    assert!(s.updates.next.is_some());
    s.prefs.auto_check = false;
    s.schedule_check(&mut tx);
    assert!(s.updates.next.is_none());
    assert!(!s.poll_updates(&mut tx));
    assert!(s.updates.task.is_none());
    s.updates.phase = Phase::Ready;
    s.ops.writing = true;
    s.restart_update(&mut tx);
    assert!(!s.updates.restarting);
    s.ops.writing = false;
    s.queue.running = true;
    s.restart_update(&mut tx);
    assert!(!s.updates.restarting);
    s.queue.running = false;
    s.editor.confirm_exit = true;
    s.restart_update(&mut tx);
    assert!(!s.updates.restarting);
    s.editor.confirm_exit = false;
    s.restart_update(&mut tx);
    assert!(s.updates.restarting);
}

#[test]
fn toast_closes_by_itself_only_when_nothing_is_left_to_do() {
    let mut s = State::default();
    let mut tx = Tx::default();
    let past = std::time::Instant::now() - Duration::from_secs(1);
    for (phase, closes) in [
        (Phase::Current, true),
        (Phase::Updated, true),
        (Phase::Available, false),
        (Phase::Ready, false),
        (Phase::Failed, false),
    ] {
        s.updates.phase = phase;
        s.show_updates(&mut tx);
        assert!(!s.poll_toast(&mut tx));
        assert_eq!(s.updates.until.is_some(), closes);
        s.updates.until = closes.then_some(past);
        assert_eq!(s.poll_toast(&mut tx), closes);
        assert_eq!(s.updates.visible, !closes);
    }
}

#[test]
fn next_launch_reports_how_the_restart_went() {
    let mut s = State::default();
    s.report_update();
    assert!(!s.updates.visible);
    s.prefs.updating_from = Some("0.1.0".into());
    s.report_update();
    assert_eq!(s.updates.phase, Phase::Updated);
    assert!(s.prefs.updating_from.is_none());
    s.prefs.updating_from = Some(VERSION.into());
    s.report_update();
    assert_eq!(s.updates.phase, Phase::Failed);
    assert!(s.updates.visible);
}

#[test]
#[ignore = "uses the public GitHub release CDN"]
fn public_download_redirects() {
    use std::io::Read;
    let response = UreqTransport::new()
        .get(&HttpRequest {
            url: format!("{RELEASES}/latest/download/SHA256SUMS"),
            headers: vec![],
            timeout: Some(Duration::from_secs(20)),
        })
        .unwrap();
    assert_eq!(response.status, 200);
    let mut body = String::new();
    response.body.take(4096).read_to_string(&mut body).unwrap();
    assert!(body.contains("-macOS-arm64.zip"));
}

// Exercise the shipping verifier on a fresh, disposable copy of a previous release.
#[test]
#[ignore = "requires local notarized packages"]
fn signed_upgrade() {
    let old = std::env::var("DUBPLATE_PREVIOUS").unwrap();
    assert!(old.split('.').all(|n| n.parse::<u32>().is_ok()));
    let releases = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/notarized");
    let archive = |v: &str| releases.join(v).join(archive(v));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(archive(&old))
            .arg(&dir)
            .status()
            .unwrap()
            .success()
    );
    let local = Local {
        manifest: fs::read_to_string(releases.join(VERSION).join("latest.json")).unwrap(),
        zip: fs::read(archive(VERSION)).unwrap(),
    };
    let exe = dir.join("Dubplate.app/Contents/MacOS/Dubplate");
    let relaunch = std::env::var_os("DUBPLATE_TEST_RELAUNCH").is_some();
    let updates = if relaunch {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(
            home.parent().unwrap(),
            releases.parent().unwrap().canonicalize().unwrap()
        );
        assert!(
            home.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("test-update-")
        );
        assert!(!home.join("Library/Application Support/Dubplate").exists());
        home.join("Library/Application Support/Dubplate/Updates")
    } else {
        dir.join("Updates")
    };
    let app = platform(&exe, engine(&updates, &old, Arc::new(local), public_key())).unwrap();
    assert_eq!(app.version(), old);
    assert!(matches!(app.check().unwrap(),Some(Target::Restart(v)) if v==VERSION));
    app.stage(&|_, _, _| {}).unwrap();
    if relaunch {
        let path = tmp.keep();
        println!("Test install in {}", path.display());
        app.install().unwrap();
        return;
    }
    let args = app.build_handoff_args(true, std::process::id()).unwrap();
    let live = app.bundle().path.clone();
    let swapped = rune_update::tx::macos::swap(&live, &args.staged).unwrap();
    assert_eq!(macos::bundle_info(&live).unwrap().version, VERSION);
    rune_update::tx::macos::rollback(&swapped).unwrap();
    assert_eq!(macos::bundle_info(&live).unwrap().version, old);
    macos::verify_bundle(&live, ID, &policy(), true).unwrap();
    app.stage(&|_, _, _| {}).unwrap();
    app.apply_sync().unwrap();
    macos::verify_bundle(&app.bundle().path, ID, &policy(), true).unwrap();
    assert_eq!(
        macos::bundle_info(&app.bundle().path).unwrap().version,
        VERSION
    );
}
