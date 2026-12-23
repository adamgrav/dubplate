//! Append the app archive to the installer program. Runs on the release machine.
use rune_update::win_install::{SetupMeta, append_overlay};
use std::fs;

#[path = "../../../../desktop/src/update/product.rs"]
mod product;

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [setup, archive, output] = args.as_slice() else {
        return Err("Expected the setup program, app archive and output path".into());
    };
    let read = |path: &str| fs::read(path).map_err(|e| format!("{path}: {e}"));
    let mut program = read(setup)?;
    let mut meta = SetupMeta::from_product(&product::product(env!("CARGO_PKG_VERSION")));
    meta.payload_format = Some("zip".into());
    append_overlay(&mut program, &read(archive)?, &meta)?;
    fs::write(output, program).map_err(|e| format!("{output}: {e}"))
}
