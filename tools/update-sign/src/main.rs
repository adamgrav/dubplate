//! Release-only signer. The desktop receives just the public key.
use anyhow::{Context, Result, ensure};
use data_encoding::BASE64;
use rune_update::{packaging::manifest::*, zeroize::Zeroizing};
use security_framework::passwords::{get_generic_password, set_generic_password};
use std::{fs, io::Write, path::Path};

const SERVICE: &str = "Dubplate Update Signing";
const PIN: &str = "desktop/update.pub";
fn generate() -> Result<()> {
    ensure!(
        !Path::new(PIN).try_exists()?,
        "A signing key is already pinned"
    );
    let pair = generate_keypair()?;
    let public = pair.public_key_hex();
    // Address by public key so even a new checkout cannot replace a prior identity.
    set_generic_password(SERVICE, &public, pair.secret_key_base64().as_bytes())?;
    let mut file = fs::File::create_new(PIN)?;
    writeln!(file, "{public}")?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["init"] {
        return generate();
    }
    let [version, build, dir, platforms] = args.as_slice() else {
        anyhow::bail!("Expected version, build number, output directory and all or macos")
    };
    ensure!(
        version == env!("CARGO_PKG_VERSION"),
        "Signer and app versions differ"
    );
    ensure!(
        ["all", "macos"].contains(&platforms.as_str()),
        "Choose all or macos"
    );
    let public = fs::read_to_string(PIN)?;
    let encoded = Zeroizing::new(
        get_generic_password(SERVICE, public.trim())
            .context("Unlock the Dubplate signing key in Keychain")?,
    );
    let bytes = Zeroizing::new(BASE64.decode(&encoded)?);
    let pair = Ed25519Keypair::from_secret(Zeroizing::new(bytes.as_slice().try_into()?));
    ensure!(
        pair.public_key_hex() == public.trim(),
        "Keychain identity differs from pinned public key"
    );
    let dir = Path::new(dir);
    let target = |key: &str, platform: &str| -> Result<TargetArtifactInput> {
        let name = format!("Dubplate-{version}-{platform}.zip");
        let (size, checksum) =
            sha256_reader(&mut fs::File::open(dir.join(&name)).context(name.clone())?)?;
        Ok(TargetArtifactInput {
            target_key: key.into(),
            url: format!(
                "https://github.com/adamgrav/dubplate/releases/download/v{version}/{name}"
            ),
            size,
            checksum,
            patches: vec![],
        })
    };
    let mut targets = vec![target("darwin-aarch64", "macOS-arm64")?];
    if platforms == "all" {
        targets.push(target("windows-x86_64", "Windows-x64")?);
    }
    let input = ManifestBuildInput {
        app: "dubplate".into(),
        artifact: "desktop".into(),
        channel: "stable".into(),
        sequence: build.parse()?,
        version: version.clone(),
        rollout_percent: 100,
        required: false,
        notes: None,
        targets,
    };
    fs::write(
        dir.join("latest.json"),
        build_and_sign_manifest(&input, Some(pair.secret_key()))?,
    )?;
    Ok(())
}
