default:
    @just --list

fixtures:
    bash fixtures/generate.sh

ensure-fixtures:
    @if [ ! -s target/samples/cover.jpg ] || [ ! -s target/samples/03.m4a ] || [ ! -s target/samples/04.mp3 ] || [ ! -s target/samples/05.flac ] || [ ! -s target/samples/01.flac ] || [ ! -s target/samples/02.flac ] || [ fixtures/cover.rs -nt target/samples/05.flac ] || [ fixtures/synth.rs -nt target/samples/05.flac ] || [ fixtures/generate.sh -nt target/samples/05.flac ]; then bash fixtures/generate.sh; fi

run: ensure-fixtures
    cargo run --locked -p dubplate-desktop

build:
    cargo build --locked --workspace

test: ensure-fixtures
    cargo test --locked --workspace

lint:
    cargo fmt --all --check
    rustfmt --edition 2024 --check fixtures/*.rs
    nixfmt --check flake.nix nix/*.nix
    bash -n scripts/release.sh
    bash -n scripts/package.sh
    bash -n scripts/dmg/build.sh
    bash -n scripts/dmg/verify.sh
    bash -n scripts/notarize.sh
    bash -n scripts/publish.sh
    bash -n scripts/windows/remote.sh
    bash -n fixtures/generate.sh
    bash -n scripts/test-linux-vm.sh
    bash -n scripts/test-engine-consumer.sh
    node --check scripts/icon.cjs
    node --check scripts/bundle.cjs
    node --check scripts/simulate.cjs
    node --check scripts/ui-gallery.cjs
    node --check scripts/check-update.cjs
    node --check scripts/notices.cjs
    node --check scripts/windows/package.cjs
    /usr/bin/plutil -lint scripts/Info.plist
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

check: lint test build

# Keep test outputs on the local checkout's filesystem even with /tmp on tmpfs.
engine-temp := if os() == "linux" { justfile_directory() + "/target/engine-tmp" } else { env("TMPDIR", "/tmp") }

check-engine: ensure-fixtures
    cargo fmt --package dubplate-engine --check
    rustfmt --edition 2024 --check fixtures/*.rs
    nixfmt --check flake.nix nix/*.nix
    bash -n fixtures/generate.sh
    bash -n scripts/test-linux-vm.sh
    bash -n scripts/test-engine-consumer.sh
    cargo clippy --locked -p dubplate-engine --all-targets --all-features -- -D warnings
    cargo build --locked -p dubplate-engine
    mkdir -p {{quote(engine-temp)}}
    TMPDIR={{quote(engine-temp)}} cargo test --locked -p dubplate-engine

check-engine-tools: ensure-fixtures
    nix build -L --out-link target/media-tools .#media-tools
    mkdir -p {{quote(engine-temp)}}
    TMPDIR={{quote(engine-temp)}} DUBPLATE_FFMPEG="$PWD/target/media-tools/bin" cargo test --locked -p dubplate-engine

check-engine-consumer: ensure-fixtures
    cargo build --locked -p dubplate-engine
    nix build -L --out-link target/media-tools .#media-tools
    bash scripts/test-engine-consumer.sh

[linux]
test-engine-vm: ensure-fixtures
    bash scripts/test-linux-vm.sh

snapshot: ensure-fixtures
    cargo run --locked -p dubplate-desktop --features snapshots -- --scene album --chrome --scale 1 --snap target/dubplate.png

release: ensure-fixtures
    bash scripts/release.sh

bundle:
    bash scripts/release.sh
    node scripts/bundle.cjs "$(nix build --no-link --print-out-paths .#media-tools)" "$(nix build --no-link --print-out-paths .#media-notices)"

# Package programs that scripts/windows/build.ps1 built on a Windows PC.
windows programs:
    node scripts/windows/package.cjs {{quote(programs)}} "$(nix build --no-link --print-out-paths .#media-tools-windows)" "$(nix build --no-link --print-out-paths .#media-notices-windows)"

# Test, build or check on a Windows PC over SSH: test, build or check.
windows-remote action: ensure-fixtures
    bash scripts/windows/remote.sh {{quote(action)}}

package: bundle
    bash scripts/package.sh

notarize: bundle
    bash scripts/notarize.sh

notarize-resume directory:
    bash scripts/notarize.sh {{quote(directory)}}

# Push and publish the notarized release. Add --dry-run to only check it.
[positional-arguments]
publish *args:
    @bash scripts/publish.sh "$@"

check-bundle: bundle ensure-fixtures
    DUBPLATE_FFMPEG="$PWD/target/Dubplate.app/Contents/Helpers" cargo test --locked --workspace

self-check: ensure-fixtures
    cargo run --locked -p dubplate-desktop -- --self-check

bench: ensure-fixtures
    cargo test --release --locked -p dubplate-desktop measure_ -- --ignored --nocapture --test-threads=1
    cargo test --release --locked -p dubplate-engine --test conversion measure_conversion -- --ignored --nocapture

bench-long: ensure-fixtures
    @mkdir -p target/bench
    @if [ ! -s target/bench/long.flac ]; then ffmpeg -v error -nostdin -stream_loop 187 -i target/samples/01.flac -map 0:a:0 -vn -t 7200 -map_metadata -1 -c:a flac -compression_level 1 -threads 1 -n target/bench/long.flac; fi
    cargo build --release --locked -p dubplate-engine --example profile
    /usr/bin/time -l target/release/examples/profile target/bench/long.flac

check-update previous:
    node scripts/check-update.cjs {{quote(previous)}}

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
