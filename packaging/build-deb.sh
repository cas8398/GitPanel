
#!/usr/bin/env bash

set -euo pipefail

umask 022

# --------------------------------------------------
# GitPanel Debian Package Builder
# --------------------------------------------------

PACKAGE_NAME="gitpanel"
APP_ID="io.github.cas8398.GitPanel"

MAINTAINER="${DEB_MAINTAINER:-Cahyanudien Aziz Saputra <gitpanel@example.invalid>}"

HOMEPAGE="https://github.com/cas8398/gitpanel"

SCRIPT_DIR="$(
    cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
    pwd
)"

PROJECT_DIR="$(
    cd -- "$SCRIPT_DIR/.."
    pwd
)"

TARGET_DIR="$PROJECT_DIR/target"
DIST_DIR="$PROJECT_DIR/dist"

DESKTOP_SOURCE="$PROJECT_DIR/packaging/$APP_ID.desktop"

SVG_SOURCE="$PROJECT_DIR/resources/icons/$APP_ID.svg"
PNG_SOURCE="$PROJECT_DIR/resources/icons/$APP_ID.png"

BUILD_DIR=""

# --------------------------------------------------
# Helpers
# --------------------------------------------------

info() {
    printf '\033[1;34m[INFO]\033[0m %s\n' "$*"
}

success() {
    printf '\033[1;32m[OK]\033[0m %s\n' "$*"
}

warning() {
    printf '\033[1;33m[WARN]\033[0m %s\n' "$*" >&2
}

error() {
    printf '\033[1;31m[ERROR]\033[0m %s\n' "$*" >&2
}

fail() {
    error "$*"
    exit 1
}

cleanup() {
    if [[ -n "$BUILD_DIR" && -d "$BUILD_DIR" ]]; then
        rm -rf -- "$BUILD_DIR"
    fi
}

require_command() {
    command -v "$1" >/dev/null 2>&1 ||
        fail "Required command not found: $1"
}

require_file() {
    [[ -f "$1" ]] ||
        fail "Required file not found: $1"
}

print_help() {
    cat <<EOF
GitPanel Debian Package Builder

Usage:
    ./packaging/build-deb.sh
    ./packaging/build-deb.sh --help

Environment:
    DEB_MAINTAINER
        Debian package maintainer name and email.

Output:
    dist/gitpanel_<version>_<architecture>.deb

The package is built for the current native
Debian architecture.

Root privileges are not required.
EOF
}

# --------------------------------------------------
# Arguments
# --------------------------------------------------

if [[ $# -gt 0 ]]; then
    case "$1" in
        -h|--help)
            print_help
            exit 0
            ;;
        *)
            fail "Unknown argument: $1"
            ;;
    esac
fi

if [[ "$EUID" -eq 0 ]]; then
    fail "Do not run this builder as root."
fi

trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# --------------------------------------------------
# Build requirements
# --------------------------------------------------

info "Checking build requirements"

for command_name in \
    cargo \
    rustc \
    git \
    python3 \
    pkg-config \
    dpkg \
    dpkg-deb \
    dpkg-shlibdeps \
    desktop-file-validate \
    install \
    mktemp \
    du \
    sed \
    sha256sum
do
    require_command "$command_name"
done

pkg-config --exists gtk4 ||
    fail "GTK4 development libraries not found."

require_file "$PROJECT_DIR/Cargo.toml"
require_file "$PROJECT_DIR/Cargo.lock"
require_file "$PROJECT_DIR/LICENSE"
require_file "$PROJECT_DIR/README.md"

require_file "$DESKTOP_SOURCE"
require_file "$SVG_SOURCE"
require_file "$PNG_SOURCE"

desktop-file-validate "$DESKTOP_SOURCE"

if [[ "$MAINTAINER" == *$'\n'* ||
      "$MAINTAINER" == *$'\r'* ]]; then
    fail "Invalid maintainer metadata."
fi

if [[ "$MAINTAINER" == *"@example.invalid"* ]]; then
    warning "Using placeholder maintainer email."
    warning "Set DEB_MAINTAINER before public distribution."
fi

success "Build requirements satisfied"

# --------------------------------------------------
# Package metadata
# --------------------------------------------------

info "Reading Cargo package metadata"

VERSION="$(
    cargo metadata \
        --manifest-path "$PROJECT_DIR/Cargo.toml" \
        --format-version 1 \
        --no-deps \
        --locked |
    python3 -c '
import json
import sys

metadata = json.load(sys.stdin)

packages = [
    package
    for package in metadata["packages"]
    if package["name"] == "gitpanel"
]

if len(packages) != 1:
    raise SystemExit("Unable to identify GitPanel package")

print(packages[0]["version"])
'
)"

[[ -n "$VERSION" ]] ||
    fail "Unable to determine package version."

# Convert a Cargo prerelease version into
# Debian-compatible version ordering.
#
# 0.2.0-beta.1 becomes 0.2.0~beta.1

DEB_VERSION="${VERSION/-/~}"

dpkg --validate-version "$DEB_VERSION" ||
    fail "Invalid Debian version: $DEB_VERSION"

ARCH="$(dpkg --print-architecture)"

RUST_HOST="$(
    rustc -vV |
        sed -n 's/^host: //p'
)"

[[ -n "$RUST_HOST" ]] ||
    fail "Unable to determine Rust host architecture."

# Build only supported native architectures.
# Prevent accidental cross-architecture packages.

case "$ARCH:$RUST_HOST" in
    amd64:x86_64-unknown-linux-gnu)
        ;;
    arm64:aarch64-unknown-linux-gnu)
        ;;
    *)
        fail "Unsupported native build: $ARCH / $RUST_HOST"
        ;;
esac

PACKAGE_FILE="${PACKAGE_NAME}_${DEB_VERSION}_${ARCH}.deb"

OUTPUT_FILE="$DIST_DIR/$PACKAGE_FILE"

printf '\n'
printf 'Package      : %s\n' "$PACKAGE_NAME"
printf 'Version      : %s\n' "$DEB_VERSION"
printf 'Architecture : %s\n' "$ARCH"
printf 'Rust target  : %s\n' "$RUST_HOST"
printf 'Maintainer   : %s\n' "$MAINTAINER"
printf '\n'

# --------------------------------------------------
# Build release executable
# --------------------------------------------------

info "Building GitPanel release executable"

cargo build \
    --manifest-path "$PROJECT_DIR/Cargo.toml" \
    --package "$PACKAGE_NAME" \
    --bin "$PACKAGE_NAME" \
    --release \
    --locked \
    --target "$RUST_HOST" \
    --target-dir "$TARGET_DIR"

BINARY="$TARGET_DIR/$RUST_HOST/release/$PACKAGE_NAME"

[[ -x "$BINARY" ]] ||
    fail "Release executable not found: $BINARY"

success "Release executable built"

# --------------------------------------------------
# Temporary package workspace
# --------------------------------------------------

mkdir -p "$DIST_DIR"

BUILD_DIR="$(
    mktemp -d "$DIST_DIR/.gitpanel-build.XXXXXXXX"
)"

PACKAGE_ROOT="$BUILD_DIR/package"

install -d -m 0755 \
    "$PACKAGE_ROOT"

install -d -m 0755 \
    "$PACKAGE_ROOT/DEBIAN" \
    "$PACKAGE_ROOT/usr/bin" \
    "$PACKAGE_ROOT/usr/share/applications" \
    "$PACKAGE_ROOT/usr/share/doc/$PACKAGE_NAME" \
    "$PACKAGE_ROOT/usr/share/icons/hicolor/scalable/apps" \
    "$PACKAGE_ROOT/usr/share/icons/hicolor/256x256/apps"

# --------------------------------------------------
# Install executable
# --------------------------------------------------

info "Preparing executable"

install -m 0755 \
    "$BINARY" \
    "$PACKAGE_ROOT/usr/bin/$PACKAGE_NAME"

# Strip the packaged executable without modifying
# the original Cargo release executable.

if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded \
        "$PACKAGE_ROOT/usr/bin/$PACKAGE_NAME"

    success "Packaged executable stripped"
else
    warning "strip not available; retaining symbols"
fi

# --------------------------------------------------
# Desktop integration
# --------------------------------------------------

info "Preparing desktop integration"

install -m 0644 \
    "$DESKTOP_SOURCE" \
    "$PACKAGE_ROOT/usr/share/applications/$APP_ID.desktop"

# Scalable SVG icon.

install -m 0644 \
    "$SVG_SOURCE" \
    "$PACKAGE_ROOT/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"

# Bitmap fallback icon.
# The existing PNG asset is 256 x 256.

install -m 0644 \
    "$PNG_SOURCE" \
    "$PACKAGE_ROOT/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"

success "Desktop entry installed"
success "SVG icon installed"
success "PNG icon installed"

# --------------------------------------------------
# Documentation
# --------------------------------------------------

info "Preparing package documentation"

install -m 0644 \
    "$PROJECT_DIR/LICENSE" \
    "$PACKAGE_ROOT/usr/share/doc/$PACKAGE_NAME/copyright"

install -m 0644 \
    "$PROJECT_DIR/README.md" \
    "$PACKAGE_ROOT/usr/share/doc/$PACKAGE_NAME/README.md"

# --------------------------------------------------
# Runtime dependency detection
# --------------------------------------------------

info "Detecting shared library dependencies"

# dpkg-shlibdeps expects Debian source package
# metadata. Generate minimal metadata in the
# temporary workspace without modifying the repo.

mkdir -p "$BUILD_DIR/debian"

cat > "$BUILD_DIR/debian/control" <<EOF
Source: $PACKAGE_NAME
Section: vcs
Priority: optional
Maintainer: $MAINTAINER

Package: $PACKAGE_NAME
Architecture: any
Description: Lightweight native Git source control panel
EOF

SHLIB_OUTPUT="$(
    cd "$BUILD_DIR"

    dpkg-shlibdeps \
        -O \
        -e"$PACKAGE_ROOT/usr/bin/$PACKAGE_NAME"
)"

SHLIB_DEPENDS="$(
    printf '%s\n' "$SHLIB_OUTPUT" |
        sed -n 's/^shlibs:Depends=//p'
)"

[[ -n "$SHLIB_DEPENDS" ]] ||
    fail "Unable to determine runtime library dependencies."

# Explicit runtime dependencies:
#
# git:
#   GitPanel uses the system Git executable.
#
# procps:
#   Provides /bin/kill for process group termination.
#
# hicolor-icon-theme:
#   Provides the standard fallback icon theme.

DEPENDS="git, procps, hicolor-icon-theme, $SHLIB_DEPENDS"

printf '\nRuntime dependencies:\n%s\n\n' "$DEPENDS"

success "Runtime dependencies detected"

# --------------------------------------------------
# Debian control metadata
# --------------------------------------------------

info "Generating Debian package metadata"

INSTALLED_SIZE="$(
    du -sk "$PACKAGE_ROOT" |
        cut -f1
)"

cat > "$PACKAGE_ROOT/DEBIAN/control" <<EOF
Package: $PACKAGE_NAME
Version: $DEB_VERSION
Section: vcs
Priority: optional
Architecture: $ARCH
Maintainer: $MAINTAINER
Installed-Size: $INSTALLED_SIZE
Depends: $DEPENDS
Homepage: $HOMEPAGE
Description: Lightweight native Git source control panel
 GitPanel provides a standalone graphical interface for everyday
 Git source control operations on Linux.
 .
 Inspect repository status, review file differences, stage changes,
 create commits, and synchronize with configured remote repositories
 without opening a full integrated development environment.
 .
 Built with Rust and GTK4, using the system Git executable.
EOF

chmod 0644 "$PACKAGE_ROOT/DEBIAN/control"

success "Package metadata generated"

# --------------------------------------------------
# Package integrity metadata
# --------------------------------------------------

info "Generating package file checksums"

(
    cd "$PACKAGE_ROOT"

    find usr -type f -print0 |
        sort -z |
        xargs -0 md5sum
) > "$PACKAGE_ROOT/DEBIAN/md5sums"

chmod 0644 "$PACKAGE_ROOT/DEBIAN/md5sums"

# --------------------------------------------------
# Build Debian package
# --------------------------------------------------

info "Building Debian package"

TEMP_PACKAGE="$BUILD_DIR/$PACKAGE_FILE"

dpkg-deb \
    --root-owner-group \
    -Zxz \
    -z6 \
    --build \
    "$PACKAGE_ROOT" \
    "$TEMP_PACKAGE"

# Validate the generated package before publishing.

dpkg-deb --info "$TEMP_PACKAGE" >/dev/null

dpkg-deb --contents "$TEMP_PACKAGE" >/dev/null

# Publish the completed package only after a
# successful build and structural verification.

mv -f -- "$TEMP_PACKAGE" "$OUTPUT_FILE"

# --------------------------------------------------
# Distribution checksum
# --------------------------------------------------

info "Generating SHA-256 checksum"

(
    cd "$DIST_DIR"

    sha256sum "$PACKAGE_FILE" \
        > "$PACKAGE_FILE.sha256"
)

# --------------------------------------------------
# Final output
# --------------------------------------------------

printf '\n'
success "GitPanel Debian package created"
printf '\n'

printf 'Package      : %s\n' "$OUTPUT_FILE"
printf 'Version      : %s\n' "$DEB_VERSION"
printf 'Architecture : %s\n' "$ARCH"

printf 'Package size : %s\n' "$(
    du -h "$OUTPUT_FILE" |
        cut -f1
)"

printf 'Checksum     : %s.sha256\n' "$OUTPUT_FILE"

printf '\n'
printf 'Install:\n\n'
printf '    sudo apt install "%s"\n' "$OUTPUT_FILE"

printf '\n'
printf 'Verify:\n\n'
printf '    gitpanel --version\n'

printf '\n'
printf 'Uninstall:\n\n'
printf '    sudo apt remove %s\n' "$PACKAGE_NAME"

printf '\n'
