#!/usr/bin/env bash
# RustShot Linux dependency checker, Zero-Bloat policy verifier, and builder.
#
# Usage:
#   ./scripts/build.sh
#   ./scripts/build.sh --fresh
#   ./scripts/build.sh --profile release
#   ./scripts/build.sh --check-only
#   ./scripts/build.sh --skip-tests --max-size-kb 250

set -euo pipefail

PROFILE="release-min"
SKIP_TESTS=0
CHECK_ONLY=0
FRESH=0
MAX_SIZE_KB=1024

while [[ $# -gt 0 ]]; do
    case "$1" in
        --profile)
            PROFILE="${2:-}"
            shift 2
            ;;
        --skip-tests)
            SKIP_TESTS=1
            shift
            ;;
        --check-only)
            CHECK_ONLY=1
            shift
            ;;
        --fresh)
            FRESH=1
            shift
            ;;
        --max-size-kb)
            MAX_SIZE_KB="${2:-1024}"
            shift 2
            ;;
        -h|--help)
            echo "Usage: $0 [--fresh] [--profile release-min|release|dev] [--skip-tests] [--check-only] [--max-size-kb N]"
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
    C_RESET=$'\033[0m'
    C_CYAN=$'\033[1;36m'
    C_GREEN=$'\033[1;32m'
    C_WARN_BADGE=$'\033[1;43;30m'
    C_YELLOW=$'\033[1;33m'
    C_FAIL_BADGE=$'\033[1;41;97m'
    C_RED=$'\033[1;31m'
else
    C_RESET=""
    C_CYAN=""
    C_GREEN=""
    C_WARN_BADGE=""
    C_YELLOW=""
    C_FAIL_BADGE=""
    C_RED=""
fi

MISSING_DEPS=()

step() { printf "\n%s==> %s%s\n" "$C_CYAN" "$1" "$C_RESET"; }
ok()   { printf "  %s[OK]%s %s\n" "$C_GREEN" "$C_RESET" "$1"; }
warn() { printf "  %s WARN %s %s%s%s\n" "$C_WARN_BADGE" "$C_RESET" "$C_YELLOW" "$1" "$C_RESET"; }
warn_dep() {
    MISSING_DEPS+=("$1")
    warn "$1"
}
fail() { printf "  %s FAIL %s %s%s%s\n" "$C_FAIL_BADGE" "$C_RESET" "$C_RED" "$1" "$C_RESET" >&2; exit 1; }

print_missing_deps_summary() {
    if [[ "${#MISSING_DEPS[@]}" -gt 0 ]]; then
        printf "\n%s============================================================%s\n" "$C_YELLOW" "$C_RESET"
        printf "%s MISSING OPTIONAL DEPENDENCIES (%d) %s\n" "$C_WARN_BADGE" "${#MISSING_DEPS[@]}" "$C_RESET"
        for item in "${MISSING_DEPS[@]}"; do
            printf "  %s- %s%s\n" "$C_YELLOW" "$item" "$C_RESET"
        done
        printf "%s============================================================%s\n" "$C_YELLOW" "$C_RESET"
    fi
}

if [[ "$FRESH" -eq 1 ]]; then
    step "0. Checking & updating latest source code (--fresh)"
    command -v git >/dev/null 2>&1 || fail "git not found. Install git to use --fresh."
    git rev-parse --is-inside-work-tree >/dev/null 2>&1 || fail "Not a git repository."
    BRANCH="$(git rev-parse --abbrev-ref HEAD)"
    git fetch --prune || fail "git fetch failed (check network/remote)."
    LOCAL_REV="$(git rev-parse HEAD)"
    if REMOTE_REV="$(git rev-parse '@{u}' 2>/dev/null)"; then
        if [[ "$LOCAL_REV" == "$REMOTE_REV" ]]; then
            ok "Already up to date on '$BRANCH' ($(git rev-parse --short HEAD))"
        else
            if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
                fail "Tracked local changes detected; commit or stash them before running --fresh."
            fi
            OLD_SHORT="$(git rev-parse --short HEAD)"
            git pull --ff-only || fail "git pull --ff-only failed (branch diverged from upstream)."
            NEW_SHORT="$(git rev-parse --short HEAD)"
            ok "Updated '$BRANCH': $OLD_SHORT -> $NEW_SHORT"
        fi
    else
        warn "No upstream tracking branch set for '$BRANCH'; skipping pull."
    fi
fi

step "1. Checking Rust toolchain & C linker"
command -v rustc >/dev/null 2>&1 || fail "rustc not found. Install Rust via https://rustup.rs"
command -v cargo >/dev/null 2>&1 || fail "cargo not found. Install Rust via https://rustup.rs"
ok "$(rustc --version)"
ok "$(cargo --version)"

if command -v cc >/dev/null 2>&1; then
    ok "C linker found: $(command -v cc)"
else
    fail "C linker (cc/gcc/clang) not found. Install build-essential / base-devel."
fi

if [[ "$PROFILE" == "release-min" ]]; then
    rustc --version | grep -q "nightly" || fail "Active rustc is not nightly. Ensure rustup honors rust-toolchain.toml."
    ok "Pinned nightly toolchain active (rust-toolchain.toml)"
    if command -v rustup >/dev/null 2>&1; then
        rustup component list --installed | grep -q "rust-src" || \
            fail "Component 'rust-src' missing. Run: rustup component add rust-src"
        ok "Component 'rust-src' installed"
    fi
fi

step "2. Checking Linux runtime shared libraries (dlopen)"
LDCONFIG_BIN=""
if command -v ldconfig >/dev/null 2>&1; then
    LDCONFIG_BIN="$(command -v ldconfig)"
elif [[ -x /sbin/ldconfig ]]; then
    LDCONFIG_BIN="/sbin/ldconfig"
elif [[ -x /usr/sbin/ldconfig ]]; then
    LDCONFIG_BIN="/usr/sbin/ldconfig"
fi
LDCONFIG_CACHE=""
if [[ -n "$LDCONFIG_BIN" ]]; then
    LDCONFIG_CACHE="$("$LDCONFIG_BIN" -p 2>/dev/null || true)"
fi
check_lib() {
    local lib="$1"
    local role="$2"
    if [[ -n "$LDCONFIG_CACHE" ]] && grep -Fq "$lib" <<< "$LDCONFIG_CACHE"; then
        ok "$lib ($role)"
    else
        warn_dep "$lib not detected via ldconfig ($role — optional depending on desktop session)"
    fi
}
check_lib "libpng16.so"         "PNG encoding"
check_lib "libfreetype.so.6"    "Text tool & Settings bar rendering"
check_lib "libX11.so.6"         "X11 capture, overlay & clipboard"
check_lib "libXext.so.6"        "X11 MIT-SHM fast blit"
check_lib "libwayland-client.so.0" "Wayland screencopy & overlay"
check_lib "libdbus-1.so.3"      "Wayland portal & ScreenCast D-Bus"
check_lib "libcurl.so.4"        "Imgur upload"

if command -v ffmpeg >/dev/null 2>&1; then
    FFMPEG_ENC="$(ffmpeg -hide_banner -encoders 2>/dev/null || true)"
    if grep -Fq "libx264" <<< "$FFMPEG_ENC"; then
        ok "ffmpeg + libx264 (MP4 screen recording & audio muxing)"
    else
        warn_dep "ffmpeg found, but libx264 encoder missing (MP4 recording will fall back to built-in GIF)"
    fi
else
    warn_dep "ffmpeg not found (MP4 recording will fall back to built-in GIF; install 'ffmpeg' for MP4)"
fi

if command -v gst-launch-1.0 >/dev/null 2>&1; then
    if command -v gst-inspect-1.0 >/dev/null 2>&1 && gst-inspect-1.0 pipewiresrc >/dev/null 2>&1; then
        ok "gst-launch-1.0 + pipewiresrc (Wayland zero-flash ScreenCast recording)"
    else
        warn_dep "gst-launch-1.0 found, but 'pipewiresrc' plugin missing (install gstreamer-pipewire for Wayland recording)"
    fi
else
    warn_dep "gst-launch-1.0 not found (optional: needed for PipeWire Wayland ScreenCast recording)"
fi

step "3. Verifying Zero-Bloat dependency policy (AGENTS.md)"
FORBIDDEN=(
    tokio async-std reqwest ureq hyper rustls
    serde toml clap structopt regex
    image png jpeg-decoder ab_glyph fontdue
    egui iced slint gpui gtk tauri winit wgpu pixels softbuffer
)
MANIFESTS=$(find "$REPO_ROOT" -name "Cargo.toml" -not -path "*/target/*" -not -path "*/target-min/*")
for m in $MANIFESTS; do
    for crate in "${FORBIDDEN[@]}"; do
        if grep -Eq "^[[:space:]]*${crate}[[:space:]]*=" "$m"; then
            fail "Forbidden crate '${crate}' found in $m"
        fi
    done
done
ok "Zero forbidden crates found in workspace Cargo.toml files"

if [[ "$CHECK_ONLY" -eq 1 ]]; then
    print_missing_deps_summary
    step "Check-only mode complete. Environment is ready."
    exit 0
fi

step "4. Running workspace check & unit tests"
cargo check --workspace
ok "cargo check --workspace passed"

if [[ "$SKIP_TESTS" -eq 0 ]]; then
    cargo test --workspace
    ok "cargo test --workspace passed"
else
    warn "Unit tests skipped (--skip-tests)"
fi

step "5. Building RustShot (profile: $PROFILE)"
TARGET_TRIPLE="$(rustc -vV | awk '/host:/ {print $2}')"
BIN_PATH=""
case "$PROFILE" in
    release-min)
        if cargo -Z help 2>&1 | grep -q "panic-immediate-abort"; then
            CARGO_PROFILE_RELEASE_MIN_PANIC="immediate-abort" \
            cargo build -p shot-app --profile release-min \
                --target "$TARGET_TRIPLE" --target-dir target-min \
                -Z build-std=std,panic_abort -Z panic-immediate-abort
        else
            cargo build -p shot-app --profile release-min \
                --target "$TARGET_TRIPLE" --target-dir target-min \
                -Z build-std=std,panic_abort -Z build-std-features=panic_immediate_abort
        fi
        BIN_PATH="$REPO_ROOT/target-min/$TARGET_TRIPLE/release-min/RustShot"
        ;;
    release)
        cargo build -p shot-app --release
        BIN_PATH="$REPO_ROOT/target/release/RustShot"
        ;;
    dev)
        cargo build -p shot-app
        BIN_PATH="$REPO_ROOT/target/debug/RustShot"
        ;;
    *)
        fail "Unknown profile: $PROFILE"
        ;;
esac

[[ -f "$BIN_PATH" ]] || fail "Expected binary not found at: $BIN_PATH"
BYTES=$(stat -c%s "$BIN_PATH")
KB=$(awk "BEGIN {printf \"%.2f\", $BYTES / 1024}")

step "6. Build summary & KPI Gate"
ok "Output : $BIN_PATH"
ok "Size   : ${KB} KB (${BYTES} bytes)"

if [[ "$PROFILE" == "release-min" ]]; then
    OVER=$(awk "BEGIN {print ($BYTES > $MAX_SIZE_KB * 1024) ? 1 : 0}")
    if [[ "$OVER" -eq 1 ]]; then
        fail "Binary size (${KB} KB) exceeds KPI Gate (< ${MAX_SIZE_KB} KB)!"
    fi
    ok "KPI Gate passed (${KB} KB <= ${MAX_SIZE_KB} KB)"
fi
print_missing_deps_summary

