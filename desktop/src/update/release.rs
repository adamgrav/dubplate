//! The signed release feed. Every platform reads the same manifest and accepts
//! only its own archive from the matching GitHub release.
use super::RELEASES;
use rune_update::{
    config::UpdaterConfig,
    engine::UpdateEngine,
    feed::{CheckCtx, Feed, FeedOutcome, GitHubReleasesFeed},
    model::{DeliveryMode, PayloadFormat, UpdateError},
    store::FileUpdateStore,
    transport::Transport,
};
use std::{path::Path, sync::Arc};

#[cfg(target_os = "macos")]
pub const TARGET: &str = "darwin-aarch64";
#[cfg(target_os = "macos")]
const PLATFORM: &str = "macOS-arm64";
#[cfg(windows)]
pub const TARGET: &str = "windows-x86_64";
#[cfg(windows)]
const PLATFORM: &str = "Windows-x64";

pub fn archive(version: &str) -> String {
    format!("Dubplate-{version}-{PLATFORM}.zip")
}

struct Stable;
impl Feed for Stable {
    fn id(&self) -> &str {
        "dubplate-stable"
    }
    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        let result = GitHubReleasesFeed::latest_download("adamgrav", "dubplate").check(ctx)?;
        if let FeedOutcome::Available(c) = &result {
            // The signature covers release identity, size and digest. Restrict URLs separately.
            let v = &c.offer.version;
            let url = format!("{RELEASES}/download/v{v}/{}", archive(v));
            if c.app != "dubplate"
                || c.artifact != "desktop"
                || c.channel != "stable"
                || c.target_key != TARGET
                || c.offer.sequence.unwrap_or(0) == 0
                || c.offer.delivery != DeliveryMode::InAppRestart
                || c.fallback.is_some()
                || v.split('.').count() != 3
                || !v.split('.').all(|n| n.parse::<u32>().is_ok())
                || !c.offer.payload.as_ref().is_some_and(|p| {
                    p.url == url
                        && p.format == PayloadFormat::Zip
                        && p.deltas.is_empty()
                        && (1..=256 * 1024 * 1024).contains(&p.size)
                })
            {
                return Err(UpdateError::verification("Unexpected Dubplate release"));
            }
        }
        Ok(result)
    }
}

pub fn public_key() -> [u8; 32] {
    data_encoding::HEXLOWER
        .decode(include_str!("../../update.pub").trim().as_bytes())
        .unwrap()
        .try_into()
        .unwrap()
}

/// Settings shared by every platform. The caller adds its own code signing policy.
pub fn config(dir: &Path, version: &str, key: [u8; 32]) -> UpdaterConfig {
    let mut cfg = UpdaterConfig::new("Dubplate", version);
    cfg.bundle_id = super::ID.into();
    cfg.prewarm = false;
    cfg.auto_check = false;
    cfg.updates_dir = Some(dir.into());
    cfg.trust.ed25519_public_keys = vec![key];
    cfg.trust.enforce_monotonic_sequence = true;
    cfg
}

pub fn engine(dir: &Path, cfg: UpdaterConfig, transport: Arc<dyn Transport>) -> UpdateEngine {
    UpdateEngine::new(
        cfg,
        Arc::new(Stable),
        transport,
        Arc::new(FileUpdateStore::new(dir.join("state.json"))),
    )
}
