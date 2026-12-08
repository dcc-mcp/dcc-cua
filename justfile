# Unified VX + just toolchain entry point.

set shell := ["sh", "-cu"]
set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

default:
    @vx just@1.58 --list

# Verify the pinned VX and just toolchain.
toolchain-ci:
    vx just@1.58 --version

# Companion contract checks use deterministic transports, without controlling a desktop.
test-buddy:
    vx rustup run 1.95.0 cargo test -p dcc-cua-core --lib buddy_cursor_marker
    vx rustup run 1.95.0 cargo test -p dcc-cua-host --lib tests::buddy

build-buddy:
    vx rustup run 1.95.0 cargo build -p dcc-cua-cli --bin dcc-cua
