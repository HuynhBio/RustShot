#!/usr/bin/env bash
# RustShot Linux dependency detector & installer for all major distributions.
#
# Supports:
#   - Debian / Ubuntu / Linux Mint / Pop!_OS / Kali (apt)
#   - Arch / Manjaro / EndeavourOS / CachyOS / Garuda (pacman)
#   - Fedora / RHEL / Rocky / AlmaLinux / Nobara (dnf)
#   - openSUSE Tumbleweed / Leap (zypper)
#   - Alpine Linux (apk)
#   - Void Linux (xbps-install)
#   - Solus (eopkg)
#   - Gentoo Linux (emerge / Portage)
#
# Usage:
#   ./scripts/install-deps-linux.sh              # Detect missing deps & prompt to install
#   ./scripts/install-deps-linux.sh -y           # Auto-install missing deps without prompt
#   ./scripts/install-deps-linux.sh --check-only # Check only, do not install anything
#   ./scripts/install-deps-linux.sh --no-record  # Skip optional MP4/PipeWire recording deps

set -euo pipefail

AUTO_YES=0
CHECK_ONLY=0
INCLUDE_RECORD=1

while [[ $# -gt 0 ]]; do
    case "$1" in
        -y|--yes)
            AUTO_YES=1
            shift
            ;;
        --check-only)
            CHECK_ONLY=1
            shift
            ;;
        --no-record)
            INCLUDE_RECORD=0
            shift
            ;;
        -h|--help)
            cat <<'EOF'
RustShot Linux Dependency Checker & Installer
Usage: ./scripts/install-deps-linux.sh [OPTIONS]

Options:
  -y, --yes       Install missing packages automatically without asking
  --check-only    Only detect and report missing dependencies (dry run)
  --no-record     Skip optional MP4/Wayland recording tools (ffmpeg, gstreamer-pipewire)
  -h, --help      Show this help message
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $1 (use -h for help)" >&2
            exit 1
            ;;
    esac
done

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

step() { printf "\n%s==> %s%s\n" "$C_CYAN" "$1" "$C_RESET"; }
ok()   { printf "  %s[OK]%s %s\n" "$C_GREEN" "$C_RESET" "$1"; }
miss() { printf "  %s MISSING %s %s%s%s\n" "$C_WARN_BADGE" "$C_RESET" "$C_YELLOW" "$1" "$C_RESET"; }
fail() { printf "  %s FAIL %s %s%s%s\n" "$C_FAIL_BADGE" "$C_RESET" "$C_RED" "$1" "$C_RESET" >&2; exit 1; }

# ---------------------------------------------------------------------------
# 1. Detect Linux distribution & package manager
# ---------------------------------------------------------------------------
step "1. Detecting Linux distribution & package manager"

DISTRO_NAME="Unknown Linux"
DISTRO_ID=""
DISTRO_LIKE=""
if [[ -r /etc/os-release ]]; then
    # shellcheck disable=SC1091
    source /etc/os-release
    DISTRO_NAME="${PRETTY_NAME:-${NAME:-Unknown Linux}}"
    DISTRO_ID="${ID:-}"
    DISTRO_LIKE="${ID_LIKE:-}"
fi

PKG_MGR=""
if command -v apt-get >/dev/null 2>&1; then
    PKG_MGR="apt"
elif command -v pacman >/dev/null 2>&1; then
    PKG_MGR="pacman"
elif command -v dnf >/dev/null 2>&1; then
    PKG_MGR="dnf"
elif command -v zypper >/dev/null 2>&1; then
    PKG_MGR="zypper"
elif command -v apk >/dev/null 2>&1; then
    PKG_MGR="apk"
elif command -v xbps-install >/dev/null 2>&1; then
    PKG_MGR="xbps"
elif command -v eopkg >/dev/null 2>&1; then
    PKG_MGR="eopkg"
elif command -v emerge >/dev/null 2>&1; then
    PKG_MGR="emerge"
fi

ok "Distro  : $DISTRO_NAME"
if [[ -n "$PKG_MGR" ]]; then
    ok "Manager : $PKG_MGR"
else
    fail "Unsupported package manager (expected apt, pacman, dnf, zypper, apk, xbps, eopkg, or emerge)."
fi

# Helper: pick first available apt package name (handles Debian 13/Ubuntu 24.04 t64 transitions).
apt_pick() {
    local cand
    for cand in "$@"; do
        if apt-cache show "$cand" >/dev/null 2>&1; then
            echo "$cand"
            return 0
        fi
    done
    echo "$1"
}

# Map logical capability -> distro package names.
map_pkgs() {
    local cap="$1"
    case "$PKG_MGR:$cap" in
        # --- C compiler / linker ---
        apt:cc)             echo "build-essential" ;;
        pacman:cc)          echo "base-devel" ;;
        dnf:cc)             echo "gcc" ;;
        zypper:cc)          echo "gcc" ;;
        apk:cc)             echo "build-base" ;;
        xbps:cc)            echo "base-devel" ;;
        eopkg:cc)           echo "system.devel" ;;
        emerge:cc)          echo "sys-devel/gcc" ;;

        # --- libpng16 ---
        apt:png)            apt_pick "libpng16-16t64" "libpng16-16" ;;
        pacman:png)         echo "libpng" ;;
        dnf:png)            echo "libpng" ;;
        zypper:png)         echo "libpng16-16" ;;
        apk:png)            echo "libpng" ;;
        xbps:png)           echo "libpng" ;;
        eopkg:png)          echo "libpng" ;;
        emerge:png)         echo "media-libs/libpng" ;;

        # --- libfreetype6 ---
        apt:freetype)       echo "libfreetype6" ;;
        pacman:freetype)    echo "freetype2" ;;
        dnf:freetype)       echo "freetype" ;;
        zypper:freetype)    echo "libfreetype6" ;;
        apk:freetype)       echo "freetype" ;;
        xbps:freetype)      echo "freetype" ;;
        eopkg:freetype)     echo "freetype2" ;;
        emerge:freetype)    echo "media-libs/freetype" ;;

        # --- libX11 + libXext ---
        apt:x11)            echo "libx11-6 libxext6" ;;
        pacman:x11)         echo "libx11 libxext" ;;
        dnf:x11)            echo "libX11 libXext" ;;
        zypper:x11)         echo "libX11-6 libXext6" ;;
        apk:x11)            echo "libx11 libxext" ;;
        xbps:x11)           echo "libX11 libXext" ;;
        eopkg:x11)          echo "libx11 libxext" ;;
        emerge:x11)         echo "x11-libs/libX11 x11-libs/libXext" ;;

        # --- libwayland-client ---
        apt:wayland)        echo "libwayland-client0" ;;
        pacman:wayland)     echo "wayland" ;;
        dnf:wayland)        echo "libwayland-client" ;;
        zypper:wayland)     echo "libwayland-client0" ;;
        apk:wayland)        echo "wayland-libs-client" ;;
        xbps:wayland)       echo "wayland" ;;
        eopkg:wayland)      echo "wayland" ;;
        emerge:wayland)     echo "dev-libs/wayland" ;;

        # --- libdbus-1 ---
        apt:dbus)           echo "libdbus-1-3" ;;
        pacman:dbus)        echo "dbus" ;;
        dnf:dbus)           echo "dbus-libs" ;;
        zypper:dbus)        echo "libdbus-1-3" ;;
        apk:dbus)           echo "dbus-libs" ;;
        xbps:dbus)          echo "dbus-libs" ;;
        eopkg:dbus)         echo "dbus" ;;
        emerge:dbus)        echo "sys-apps/dbus" ;;

        # --- libcurl ---
        apt:curl)           apt_pick "libcurl4t64" "libcurl4" ;;
        pacman:curl)        echo "curl" ;;
        dnf:curl)           echo "libcurl" ;;
        zypper:curl)        echo "libcurl4" ;;
        apk:curl)           echo "libcurl" ;;
        xbps:curl)          echo "libcurl" ;;
        eopkg:curl)         echo "curl" ;;
        emerge:curl)        echo "net-misc/curl" ;;

        # --- ffmpeg (MP4 recording + audio) ---
        apt:ffmpeg)         echo "ffmpeg" ;;
        pacman:ffmpeg)      echo "ffmpeg" ;;
        dnf:ffmpeg)         echo "ffmpeg" ;;
        zypper:ffmpeg)      echo "ffmpeg" ;;
        apk:ffmpeg)         echo "ffmpeg" ;;
        xbps:ffmpeg)        echo "ffmpeg" ;;
        eopkg:ffmpeg)       echo "ffmpeg" ;;
        emerge:ffmpeg)      echo "media-video/ffmpeg" ;;

        # --- GStreamer + PipeWire (Wayland ScreenCast recording) ---
        apt:gst-pw)         echo "gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-pipewire" ;;
        pacman:gst-pw)      echo "gstreamer gst-plugins-base gst-plugins-good gst-plugin-pipewire" ;;
        dnf:gst-pw)         echo "gstreamer1 gstreamer1-plugins-base gstreamer1-plugins-good pipewire-gstreamer" ;;
        zypper:gst-pw)      echo "gstreamer-utils gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugin-pipewire" ;;
        apk:gst-pw)         echo "gstreamer-tools gst-plugins-base gst-plugins-good pipewire-gst" ;;
        xbps:gst-pw)        echo "gstreamer1 gst-plugins-base1 gst-plugins-good1 gstreamer1-pipewire" ;;
        eopkg:gst-pw)       echo "gstreamer-1.0 gstreamer-1.0-plugins-base gstreamer-1.0-plugins-good pipewire" ;;
        emerge:gst-pw)      echo "media-libs/gstreamer media-libs/gst-plugins-base media-libs/gst-plugins-good media-video/pipewire" ;;

        # --- Native Save As dialog helper (zenity) ---
        apt:dialog)         echo "zenity" ;;
        pacman:dialog)      echo "zenity" ;;
        dnf:dialog)         echo "zenity" ;;
        zypper:dialog)      echo "zenity" ;;
        apk:dialog)         echo "zenity" ;;
        xbps:dialog)        echo "zenity" ;;
        eopkg:dialog)       echo "zenity" ;;
        emerge:dialog)      echo "gnome-extra/zenity" ;;
    esac
}

# ---------------------------------------------------------------------------
# 2. Scan system dependencies
# ---------------------------------------------------------------------------
step "2. Scanning required & optional dependencies"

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

has_lib() {
    local lib="$1"
    if [[ -n "$LDCONFIG_CACHE" ]] && grep -Fq "$lib" <<< "$LDCONFIG_CACHE"; then
        return 0
    fi
    # Fallback for Alpine (musl) or systems without ldconfig cache.
    compgen -G "/usr/lib/${lib}*" >/dev/null 2>&1 \
        || compgen -G "/usr/lib64/${lib}*" >/dev/null 2>&1 \
        || compgen -G "/usr/lib/*-linux-gnu/${lib}*" >/dev/null 2>&1 \
        || compgen -G "/lib/${lib}*" >/dev/null 2>&1
}

MISSING_CAPS=()
add_missing() {
    local cap="$1"
    local c
    for c in "${MISSING_CAPS[@]:-}"; do
        [[ "$c" == "$cap" ]] && return 0
    done
    MISSING_CAPS+=("$cap")
}

# C linker
if command -v cc >/dev/null 2>&1; then
    ok "C linker ($(command -v cc))"
else
    miss "C linker (cc/gcc)"
    add_missing "cc"
fi

# Shared libraries (dlopen)
if has_lib "libpng16.so"; then
    ok "libpng16.so (PNG encode/decode)"
else
    miss "libpng16.so (PNG encode/decode)"
    add_missing "png"
fi

if has_lib "libfreetype.so.6"; then
    ok "libfreetype.so.6 (Text tool & Settings bar)"
else
    miss "libfreetype.so.6 (Text tool & Settings bar)"
    add_missing "freetype"
fi

if has_lib "libX11.so.6" && has_lib "libXext.so.6"; then
    ok "libX11.so.6 + libXext.so.6 (X11/XWayland overlay & capture)"
else
    miss "libX11.so.6 / libXext.so.6 (X11/XWayland overlay & capture)"
    add_missing "x11"
fi

if has_lib "libwayland-client.so.0"; then
    ok "libwayland-client.so.0 (Wayland screencopy)"
else
    miss "libwayland-client.so.0 (Wayland screencopy)"
    add_missing "wayland"
fi

if has_lib "libdbus-1.so.3"; then
    ok "libdbus-1.so.3 (Wayland portal & ScreenCast D-Bus)"
else
    miss "libdbus-1.so.3 (Wayland portal & ScreenCast D-Bus)"
    add_missing "dbus"
fi

if has_lib "libcurl.so.4"; then
    ok "libcurl.so.4 (Imgur upload)"
else
    miss "libcurl.so.4 (Imgur upload)"
    add_missing "curl"
fi

# Save As dialog helper (zenity or kdialog)
if command -v zenity >/dev/null 2>&1 || command -v kdialog >/dev/null 2>&1; then
    ok "Native file dialog helper (zenity/kdialog)"
else
    miss "zenity / kdialog (Save As & folder picker dialogs)"
    add_missing "dialog"
fi

# Screen recording dependencies (MP4 + Wayland PipeWire)
if [[ "$INCLUDE_RECORD" -eq 1 ]]; then
    if command -v ffmpeg >/dev/null 2>&1; then
        FFMPEG_ENC="$(ffmpeg -hide_banner -encoders 2>/dev/null || true)"
        if grep -Fq "libx264" <<< "$FFMPEG_ENC"; then
            ok "ffmpeg + libx264 (MP4 recording & audio muxing)"
        else
            miss "ffmpeg lacks libx264 encoder (MP4 recording)"
            add_missing "ffmpeg"
        fi
    else
        miss "ffmpeg (MP4 recording & audio muxing)"
        add_missing "ffmpeg"
    fi

    if command -v gst-launch-1.0 >/dev/null 2>&1 \
        && command -v gst-inspect-1.0 >/dev/null 2>&1 \
        && gst-inspect-1.0 pipewiresrc >/dev/null 2>&1 \
        && gst-inspect-1.0 videocrop >/dev/null 2>&1; then
        ok "gst-launch-1.0 + pipewiresrc + videocrop (Wayland ScreenCast recording)"
    else
        miss "gst-launch-1.0 / pipewiresrc / videocrop (Wayland ScreenCast recording)"
        add_missing "gst-pw"
    fi
fi

# Rust toolchain check
RUST_MISSING=0
RUST_SRC_MISSING=0
if command -v rustc >/dev/null 2>&1 && command -v cargo >/dev/null 2>&1; then
    ok "Rust toolchain ($(rustc --version))"
    if command -v rustup >/dev/null 2>&1; then
        INSTALLED_COMPS="$(rustup component list --installed 2>/dev/null || true)"
        if grep -Fq "rust-src" <<< "$INSTALLED_COMPS"; then
            ok "rustup component 'rust-src' (needed for release-min)"
        else
            miss "rustup component 'rust-src' (needed for release-min)"
            RUST_SRC_MISSING=1
        fi
    fi
else
    miss "Rust toolchain (rustc/cargo via rustup)"
    RUST_MISSING=1
fi

# ---------------------------------------------------------------------------
# 3. Resolve package list & install
# ---------------------------------------------------------------------------
PKGS_TO_INSTALL=()
for cap in "${MISSING_CAPS[@]:-}"; do
    [[ -z "$cap" ]] && continue
    for p in $(map_pkgs "$cap"); do
        already=0
        for existing in "${PKGS_TO_INSTALL[@]:-}"; do
            [[ "$existing" == "$p" ]] && already=1 && break
        done
        [[ "$already" -eq 0 ]] && PKGS_TO_INSTALL+=("$p")
    done
done

if [[ "${#PKGS_TO_INSTALL[@]}" -eq 0 && "$RUST_MISSING" -eq 0 && "$RUST_SRC_MISSING" -eq 0 ]]; then
    step "All dependencies are already installed! Ready to run ./scripts/build.sh"
    exit 0
fi

step "3. Summary of missing dependencies"
if [[ "${#PKGS_TO_INSTALL[@]}" -gt 0 ]]; then
    printf "  %sSystem packages (%s):%s %s\n" "$C_YELLOW" "$PKG_MGR" "$C_RESET" "${PKGS_TO_INSTALL[*]}"
fi
if [[ "$RUST_MISSING" -eq 1 ]]; then
    printf "  %sRust toolchain:%s Install via https://rustup.rs\n" "$C_YELLOW" "$C_RESET"
fi
if [[ "$RUST_SRC_MISSING" -eq 1 ]]; then
    printf "  %sRust component:%s rustup component add rust-src\n" "$C_YELLOW" "$C_RESET"
fi

if [[ "$CHECK_ONLY" -eq 1 ]]; then
    printf "\n%sCheck-only mode: no changes were made.%s\n" "$C_CYAN" "$C_RESET"
    exit 0
fi

if [[ "$AUTO_YES" -eq 0 ]]; then
    printf "\nInstall missing dependencies now? [Y/n] "
    read -r REPLY
    if [[ -n "$REPLY" && ! "$REPLY" =~ ^[Yy]$ ]]; then
        echo "Aborted by user."
        exit 0
    fi
fi

# Install system packages
if [[ "${#PKGS_TO_INSTALL[@]}" -gt 0 ]]; then
    step "4. Installing system packages via $PKG_MGR"
    SUDO=""
    if [[ "$(id -u)" -ne 0 ]]; then
        if command -v sudo >/dev/null 2>&1; then
            SUDO="sudo"
        elif command -v doas >/dev/null 2>&1; then
            SUDO="doas"
        else
            fail "Root privileges required to install packages (install sudo/doas or run as root)."
        fi
    fi

    case "$PKG_MGR" in
        apt)
            $SUDO apt-get update
            $SUDO apt-get install -y "${PKGS_TO_INSTALL[@]}"
            ;;
        pacman)
            $SUDO pacman -Sy --needed --noconfirm "${PKGS_TO_INSTALL[@]}"
            ;;
        dnf)
            if ! $SUDO dnf install -y "${PKGS_TO_INSTALL[@]}"; then
                printf "  %sNote:%s On Fedora/RHEL, 'ffmpeg' may require RPM Fusion Free repository.\n" "$C_YELLOW" "$C_RESET"
                exit 1
            fi
            ;;
        zypper)
            $SUDO zypper --non-interactive install "${PKGS_TO_INSTALL[@]}"
            ;;
        apk)
            $SUDO apk add --no-cache "${PKGS_TO_INSTALL[@]}"
            ;;
        xbps)
            $SUDO xbps-install -Sy "${PKGS_TO_INSTALL[@]}"
            ;;
        eopkg)
            $SUDO eopkg install -y "${PKGS_TO_INSTALL[@]}"
            ;;
        emerge)
            printf "  %sGentoo USE hint:%s Ensure USE='x264' for media-video/ffmpeg and USE='gstreamer' for media-video/pipewire.\n" "$C_YELLOW" "$C_RESET"
            $SUDO emerge --noreplace --ask=n "${PKGS_TO_INSTALL[@]}"
            ;;
    esac
    ok "System packages installed."
fi

# Install Rust / rust-src if requested
if [[ "$RUST_MISSING" -eq 1 ]]; then
    step "5. Installing Rust via rustup"
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
        # shellcheck disable=SC1091
        [[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
        ok "Rust installed via rustup."
    else
        fail "curl not found; please install Rust manually from https://rustup.rs"
    fi
fi

if [[ "$RUST_SRC_MISSING" -eq 1 ]] || [[ "$RUST_MISSING" -eq 1 ]]; then
    if command -v rustup >/dev/null 2>&1; then
        rustup component add rust-src
        ok "Component 'rust-src' installed."
    fi
fi

step "Done! You can now build RustShot with: ./scripts/build.sh"
