use super::*;
use crate::update::{RELEASES, release::archive};
use rune_update::{
    packaging::manifest::*,
    transport::{HttpRequest, HttpResponse, TransportError},
};
use std::{fs, io::Cursor, path::PathBuf, process::Command};

struct Local {
    manifest: String,
    zip: Vec<u8>,
}
impl Transport for Local {
    fn get(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let data = if req.url == format!("{RELEASES}/latest/download/latest.json") {
            self.manifest.as_bytes().to_owned()
        } else {
            assert!(req.url.ends_with("-Windows-x64.zip"), "{}", req.url);
            self.zip.clone()
        };
        Ok(HttpResponse {
            status: 200,
            headers: vec![],
            body: Box::new(Cursor::new(data)),
        })
    }
}

/// A signed release that also lists the Mac archive, as published ones do.
fn feed(key: &Ed25519Keypair, version: &str, zip: Vec<u8>) -> Local {
    let (size, checksum) = sha256_reader(&mut zip.as_slice()).unwrap();
    let input = ManifestBuildInput {
        app: "dubplate".into(),
        artifact: "desktop".into(),
        channel: "stable".into(),
        sequence: 3,
        version: version.into(),
        rollout_percent: 100,
        required: false,
        notes: None,
        targets: [
            (
                "darwin-aarch64",
                format!("Dubplate-{version}-macOS-arm64.zip"),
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

struct Copy {
    root: PathBuf,
    updates: PathBuf,
    key: Ed25519Keypair,
    dir: tempfile::TempDir,
}
impl Copy {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dubplate_engine::save::storage::canonicalize(dir.path())
            .unwrap()
            .join("Dubplate");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Dubplate.exe"), "original").unwrap();
        Self {
            updates: root.with_file_name("Updates"),
            root,
            key: generate_keypair().unwrap(),
            dir,
        }
    }
    fn look(&self, version: &str, feed: Local) -> Result<Event, String> {
        look(
            &self.root.join("Dubplate.exe"),
            engine(&self.updates, version, Arc::new(feed), self.key.public_key),
        )
    }
    /// An archive laid out like the packaged one.
    fn zip(&self) -> Vec<u8> {
        let app = self.dir.path().join("next/Dubplate");
        fs::create_dir_all(app.join("Helpers")).unwrap();
        fs::write(app.join("Dubplate.exe"), "replacement").unwrap();
        fs::write(app.join("Helpers/ffmpeg.exe"), "helper").unwrap();
        let zip = self.dir.path().join("next.zip");
        let status = Command::new(r"C:\Windows\System32\tar.exe")
            .args(["-a", "-cf"])
            .arg(&zip)
            .arg("-C")
            .arg(self.dir.path().join("next"))
            .arg("Dubplate")
            .status()
            .unwrap();
        assert!(status.success());
        fs::read(zip).unwrap()
    }
    fn original(&self) -> bool {
        fs::read(self.root.join("Dubplate.exe")).unwrap() == b"original"
    }
}

#[test]
fn only_installed_copies_replace_their_folder() {
    let copy = Copy::new();
    // Somebody unpacked the archive into a folder with files of their own.
    fs::write(copy.root.join("thesis.docx"), "mine").unwrap();
    let release = || feed(&copy.key, "9.0.0", b"archive".to_vec());
    assert!(matches!(copy.look("0.1.1", release()), Ok(Event::Manual)));
    assert!(matches!(copy.look("9.0.0", release()), Ok(Event::Current)));
    win_install::write_receipt(&product("0.1.1"), &copy.root).unwrap();
    assert!(matches!(
        copy.look("0.1.1", release()),
        Ok(Event::Available(v, _)) if v == "9.0.0"
    ));
    // A receipt that moved with its folder no longer vouches for it.
    let moved = copy.root.with_file_name("Moved");
    fs::rename(&copy.root, &moved).unwrap();
    assert!(!installed(&moved));
}

#[test]
fn unsigned_and_altered_releases_are_refused() {
    let copy = Copy::new();
    win_install::write_receipt(&product("0.1.1"), &copy.root).unwrap();
    let stranger = generate_keypair().unwrap();
    assert!(
        copy.look("0.1.1", feed(&stranger, "9.0.0", b"archive".to_vec()))
            .is_err()
    );
    let mut spoof = feed(&copy.key, "9.0.0", b"archive".to_vec());
    spoof.manifest = spoof.manifest.replace("github.com", "example.org");
    assert!(copy.look("0.1.1", spoof).is_err());

    let mut cut = feed(&copy.key, "9.0.0", b"archive".to_vec());
    cut.zip = b"Archive".to_vec();
    let Ok(Event::Available(_, app)) = copy.look("0.1.1", cut) else {
        panic!("Expected an update");
    };
    assert!(stage(&app, &|_, _, _| {}).is_err());
    assert!(install(&app).is_err());
    assert!(copy.original());
}

#[test]
fn supervisor_accepts_only_the_staged_update() {
    let copy = Copy::new();
    win_install::write_receipt(&product(VERSION), &copy.root).unwrap();
    let Ok(Event::Available(_, app)) = copy.look("0.0.1", feed(&copy.key, VERSION, copy.zip()))
    else {
        panic!("Expected an update");
    };
    stage(&app, &|_, _, _| {}).unwrap();
    assert!(copy.original());
    let staged = app.staged_dir().unwrap();
    assert!(staged.join("Helpers/ffmpeg.exe").is_file());
    let store = FileUpdateStore::new(copy.updates.join("state.json"));
    let good = WindowsApplyArgs {
        wait: 1,
        root: copy.root.clone(),
        staged,
        exe: "Dubplate.exe".into(),
        version: VERSION.into(),
        sha256: receipt::staged(&store).unwrap().sha256,
        updates: copy.updates.clone(),
        relaunch: true,
        ..Default::default()
    };
    let allows = |a: &WindowsApplyArgs| expected(a, &copy.updates, &store).is_some();
    assert!(allows(&good));
    let other = copy.root.with_file_name("Other");
    fs::create_dir(&other).unwrap();
    for change in [
        (|a, _| a.wait = 0) as fn(&mut WindowsApplyArgs, &Path),
        |a, _| a.relaunch = false,
        |a, _| a.exe = "other.exe".into(),
        |a, _| a.version = "0.0.1".into(),
        |a, _| a.sha256 = "00".into(),
        |a, other| a.root = other.into(),
        |a, other| a.staged = other.into(),
        |a, other| a.updates = other.into(),
        |a, _| a.staged = a.root.clone(),
    ] {
        let mut bad = good.clone();
        change(&mut bad, &other);
        assert!(!allows(&bad), "{bad:?}");
    }
    fs::remove_file(copy.root.join(win_install::RECEIPT)).unwrap();
    assert!(!allows(&good));
}

/// Hand a packaged app over to its own supervisor, which continues after this
/// test exits. `scripts/windows/check-update.ps1` inspects the result.
#[test]
#[ignore = "requires a packaged app and a disposable data folder"]
fn packaged_upgrade() {
    let root = PathBuf::from(std::env::var_os("DUBPLATE_TEST_ROOT").unwrap());
    let zip = fs::read(std::env::var_os("DUBPLATE_TEST_ZIP").unwrap()).unwrap();
    // The app finds the same folder on its own. Tests have no data folder.
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    let updates = local.join(r"Dubplate\Updates");
    assert!(updates.starts_with(root.parent().unwrap()));
    win_install::write_receipt(&product("0.0.1"), &root).unwrap();
    let key = generate_keypair().unwrap();
    let release = feed(&key, VERSION, zip);
    let found = look(
        &root.join("Dubplate.exe"),
        engine(&updates, "0.0.1", Arc::new(release), key.public_key),
    );
    let Ok(Event::Available(_, app)) = found else {
        panic!("Expected an update");
    };
    stage(&app, &|_, _, _| {}).unwrap();
    install(&app).unwrap();
}
