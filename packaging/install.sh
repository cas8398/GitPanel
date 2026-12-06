
#!/usr/bin/env bash

set -euo pipefail

APP_NAME="GitPanel"
APP_ID="io.github.cas8398.GitPanel"
BINARY_NAME="gitpanel"

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

PREFIX="${HOME}/.local"
DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"

BIN_DIR="${PREFIX}/bin"
APPLICATIONS_DIR="${DATA_HOME}/applications"
ICONS_DIR="${DATA_HOME}/icons/hicolor/scalable/apps"

BINARY_SOURCE="${PROJECT_DIR}/target/release/${BINARY_NAME}"
DESKTOP_SOURCE="${SCRIPT_DIR}/${APP_ID}.desktop"
ICON_SOURCE="${PROJECT_DIR}/resources/icons/${APP_ID}.svg"

BINARY_TARGET="${BIN_DIR}/${BINARY_NAME}"
DESKTOP_TARGET="${APPLICATIONS_DIR}/${APP_ID}.desktop"
ICON_TARGET="${ICONS_DIR}/${APP_ID}.svg"

info() {
    printf '\033[1;34m[INFO]\033[0m %s\n' "$*"
}

success() {
    printf '\033[1;32m[OK]\033[0m %s\n' "$*"
}

warning() {
    printf '\033[1;33m[WARN]\033[0m %s\n' "$*"
}

error() {
    printf '\033[1;31m[ERROR]\033[0m %s\n' "$*" >&2
    exit 1
}

require_command() {
    command -v "$1" >/dev/null 2>&1 \
        || error "Required command not found: $1"
}

require_file() {
    [[ -f "$1" ]] \
        || error "Required file not found: $1"
}

printf '\n'
printf '%s installer\n' "${APP_NAME}"
printf '%s\n' "----------------------------------------"
printf '\n'

# Prevent accidental root-level installation.
if [[ "${EUID}" -eq 0 ]]; then
    error "Run this installer as a normal user, without sudo."
fi

# Verify required tools.
info "Checking required tools..."

require_command cargo
require_command git
require_command install
require_command pkg-config

if ! pkg-config --exists gtk4; then
    error "GTK4 development libraries not found."
fi

success "Required tools are available."

# Verify packaging resources.
info "Checking application resources..."

require_file "${PROJECT_DIR}/Cargo.toml"
require_file "${DESKTOP_SOURCE}"
require_file "${ICON_SOURCE}"

if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "${DESKTOP_SOURCE}" \
        || error "Invalid desktop entry."

    success "Desktop entry validated."
else
    warning "desktop-file-validate is unavailable."
fi

# Build an optimized release executable.
info "Building ${APP_NAME} release..."

cd "${PROJECT_DIR}"

cargo build \
    --release \
    --locked \
    --target-dir "${PROJECT_DIR}/target"

require_file "${BINARY_SOURCE}"

success "Release build completed."

# Create user-level installation directories.
info "Preparing installation directories..."

mkdir -p \
    "${BIN_DIR}" \
    "${APPLICATIONS_DIR}" \
    "${ICONS_DIR}"

# Install executable.
info "Installing executable..."

TEMP_BINARY="$(mktemp "${BIN_DIR}/.gitpanel.XXXXXX")"

trap 'rm -f -- "${TEMP_BINARY}"' EXIT

install -m 0755 \
    "${BINARY_SOURCE}" \
    "${TEMP_BINARY}"

mv -f -- \
    "${TEMP_BINARY}" \
    "${BINARY_TARGET}"

trap - EXIT

success "Executable installed: ${BINARY_TARGET}"

# Install desktop entry.
info "Installing desktop entry..."

install -m 0644 \
    "${DESKTOP_SOURCE}" \
    "${DESKTOP_TARGET}"

success "Desktop entry installed."

# Install scalable application icon.
info "Installing application icon..."

install -m 0644 \
    "${ICON_SOURCE}" \
    "${ICON_TARGET}"

success "Application icon installed."

# Refresh desktop database when available.
if command -v update-desktop-database >/dev/null 2>&1; then
    info "Updating desktop database..."

    if update-desktop-database "${APPLICATIONS_DIR}"; then
        success "Desktop database updated."
    else
        warning "Unable to update desktop database."
    fi
fi

# Refresh icon cache when an icon theme index exists.
ICON_THEME_DIR="${DATA_HOME}/icons/hicolor"

if command -v gtk-update-icon-cache >/dev/null 2>&1 \
    && [[ -f "${ICON_THEME_DIR}/index.theme" ]]; then

    info "Updating icon cache..."

    if gtk-update-icon-cache -f "${ICON_THEME_DIR}"; then
        success "Icon cache updated."
    else
        warning "Unable to update icon cache."
    fi
fi

# Verify installation.
info "Verifying installation..."

[[ -x "${BINARY_TARGET}" ]] \
    || error "Installed executable is not executable."

require_file "${DESKTOP_TARGET}"
require_file "${ICON_TARGET}"

VERSION="$("${BINARY_TARGET}" --version)"

success "Installed ${VERSION}"

printf '\n'
printf '%s\n' "----------------------------------------"
printf '\033[1;32mInstallation completed successfully.\033[0m\n'
printf '%s\n' "----------------------------------------"
printf '\n'

printf 'Executable:    %s\n' "${BINARY_TARGET}"
printf 'Desktop entry: %s\n' "${DESKTOP_TARGET}"
printf 'Icon:          %s\n' "${ICON_TARGET}"

printf '\n'

# Check whether the executable is on PATH.
case ":${PATH}:" in
    *":${BIN_DIR}:"*)
        printf 'Run GitPanel with:\n'
        printf '  gitpanel .\n'
        printf '  gitpanel --last\n'
        printf '  gitpanel --recent\n'
        ;;

    *)
        warning "${BIN_DIR} is not in your PATH."

        printf '\n'
        printf 'Add the following to your shell profile:\n'
        printf '  export PATH="$HOME/.local/bin:$PATH"\n'

        printf '\n'
        printf 'Or run directly:\n'
        printf '  "%s" .\n' "${BINARY_TARGET}"
        ;;
esac

printf '\n'
