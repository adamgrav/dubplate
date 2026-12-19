default:
    @just --list

fixtures:
    bash samples.sh

ensure-fixtures:
    @if [ ! -s samples/05.flac ] || [ ! -s samples/01.flac ] || [ ! -s samples/02.flac ] || [ fixtures/cover.rs -nt samples/05.flac ] || [ fixtures/synth.rs -nt samples/05.flac ] || [ samples.sh -nt samples/05.flac ]; then bash samples.sh; fi

run: ensure-fixtures
    cargo run --locked -p dubplate-desktop

build:
    cargo build --locked --workspace

test: ensure-fixtures
    cargo test --locked --workspace

lint:
    cargo fmt --all --check
    rustfmt --edition 2024 --check fixtures/*.rs
    nixfmt --check flake.nix media-tools.nix
    bash -n scripts/release.sh
    node --check scripts/bundle.cjs
    /usr/bin/plutil -lint scripts/Info.plist
    cargo clippy --locked --workspace --all-targets -- -D warnings

check: lint test build

snapshot: ensure-fixtures
    cargo run --locked -p dubplate-desktop --features snapshots -- --scene album --scale 1 --snap target/dubplate.png

release: ensure-fixtures
    bash scripts/release.sh

bundle: release
    node scripts/bundle.cjs "$(nix build --no-link --print-out-paths .#media-tools)"

self-check: ensure-fixtures
    cargo run --locked -p dubplate-desktop -- --self-check
