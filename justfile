default:
    @just --list

fixtures:
    bash samples.sh

ensure-fixtures:
    @if [ ! -s samples/cover.jpg ] || [ ! -s samples/03.m4a ] || [ ! -s samples/04.mp3 ] || [ ! -s samples/05.flac ] || [ ! -s samples/01.flac ] || [ ! -s samples/02.flac ] || [ fixtures/cover.rs -nt samples/05.flac ] || [ fixtures/synth.rs -nt samples/05.flac ] || [ samples.sh -nt samples/05.flac ]; then bash samples.sh; fi

run: ensure-fixtures
    cargo run --locked -p dubplate-desktop

build:
    cargo build --locked --workspace

test: ensure-fixtures
    cargo test --locked --workspace

lint:
    cargo fmt --all --check
    rustfmt --edition 2024 --check fixtures/*.rs
    nixfmt --check flake.nix media-tools.nix media-notices.nix media-sources.nix
    bash -n scripts/release.sh
    bash -n scripts/package.sh
    bash -n samples.sh
    node --check scripts/icon.cjs
    node --check scripts/bundle.cjs
    node --check scripts/simulate.cjs
    node --check scripts/ui-gallery.cjs
    node --check scripts/notices.cjs
    /usr/bin/plutil -lint scripts/Info.plist
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

check: lint test build

snapshot: ensure-fixtures
    cargo run --locked -p dubplate-desktop --features snapshots -- --scene album --chrome --scale 1 --snap target/dubplate.png

release: ensure-fixtures
    bash scripts/release.sh

bundle:
    bash scripts/release.sh
    node scripts/bundle.cjs "$(nix build --no-link --print-out-paths .#media-tools)" "$(nix build --no-link --print-out-paths .#media-notices)"

package: bundle
    bash scripts/package.sh

check-bundle: bundle ensure-fixtures
    DUBPLATE_FFMPEG="$PWD/target/Dubplate.app/Contents/Helpers" cargo test --locked --workspace

self-check: ensure-fixtures
    cargo run --locked -p dubplate-desktop -- --self-check

bench: ensure-fixtures
    cargo test --release --locked -p dubplate-desktop measure_ -- --ignored --nocapture --test-threads=1
    cargo test --release --locked -p dubplate-engine --test conversion measure_conversion -- --ignored --nocapture

bench-long: ensure-fixtures
    @mkdir -p target/bench
    @if [ ! -s target/bench/long.flac ]; then ffmpeg -v error -nostdin -stream_loop 187 -i samples/01.flac -map 0:a:0 -vn -t 7200 -map_metadata -1 -c:a flac -compression_level 1 -threads 1 -n target/bench/long.flac; fi
    cargo build --release --locked -p dubplate-engine --example profile
    /usr/bin/time -l target/release/examples/profile target/bench/long.flac

check-kid3: ensure-fixtures
    cargo test --locked -p dubplate-engine --test album read_export_in_kid3 -- --ignored --nocapture

bench-window: ensure-fixtures
    cargo run --release --locked -p dubplate-desktop --features window-bench -- --measure-window

test-ui: ensure-fixtures
    cargo test --locked -p dubplate-desktop

[positional-arguments]
simulate *args: ensure-fixtures
    @node scripts/simulate.cjs "$@"

simulate-deep: ensure-fixtures
    @node scripts/simulate.cjs --seeds 41..45 --runs 100

[positional-arguments]
simulate-replay model token: ensure-fixtures
    @node scripts/simulate.cjs "$1" --replay "$2"

simulate-regressions: ensure-fixtures
    @node scripts/simulate.cjs --regressions

ui-gallery: ensure-fixtures
    cargo test --locked -p dubplate-desktop --features snapshots panes_move
    cargo build --locked -p dubplate-desktop --features snapshots
    @node scripts/ui-gallery.cjs
