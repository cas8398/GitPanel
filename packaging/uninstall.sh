
#!/usr/bin/env bash

set -euo pipefail

APP_NAME="GitPanel"
APP_ID="io.github.cas8398.GitPanel"
BINARY_NAME="gitpanel"

PREFIX="${HOME}/.local"
DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"

BIN_DIR="${PREFIX}/bin"
APPLICATIONS_DIR="${DATA_HOME}/applications"
ICONS_DIR="${DATA_HOME}/icons/hicolor/scalable/apps"

BINARY_TARGET="${BIN_DIR}/${BINARY_NAME}"
DESKTOP_TARGET="${APPLICATIONS_DIR}/${APP_ID}.desktop"
ICON_TARGET="${ICONS_DIR}/${APP_ID}.svg"

CONFIG_TARGET="${CONFIG_HOME}/gitpanel/config.ini"

PURGE=false
ASSUME_YES=false

REMOVED=0
MISSING=0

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

usage() {
    cat <<'EOF'
GitPanel uninstaller

USAGE:
    uninstall.sh [OPTIONS]

OPTIONS:
    --purge       Also remove configuration and repository history
    -y, --yes     Skip confirmation
    -h, --help    Display this help

EXAMPLES:
    ./packaging/uninstall.sh
    ./packaging/uninstall.sh --purge
    ./packaging/uninstall.sh --yes

By default, user configuration is preserved.

Git repositories and their contents are never removed.
EOF
}

# Parse command-line options.
while [[ "$#" -gt 0 ]]; do
    case "$1" in
        --purge)
            PURGE=true
            ;;

        -y|--yes)
            ASSUME_YES=true
            ;;

        -h|--help)
            usage
            exit 0
            ;;

        *)
            error "Unknown option: $1"
            ;;
    esac

    shift
done

# Prevent accidental root-level execution.
if [[ "${EUID}" -eq 0 ]]; then
    error "Run this uninstaller without sudo."
fi

# Follow XDG requirements for absolute paths.
if [[ "${CONFIG_HOME}" != /* ]]; then
    CONFIG_HOME="${HOME}/.config"
    CONFIG_TARGET="${CONFIG_HOME}/gitpanel/config.ini"
fi

# Remove only known application files.
remove_file() {
    local target="$1"

    if [[ -f "${target}" || -L "${target}" ]]; then
        rm -- "${target}"

        success "Removed: ${target}"

        REMOVED=$((REMOVED + 1))

    elif [[ -e "${target}" ]]; then
        error "Refusing to remove unexpected file type: ${target}"

    else
        info "Not installed: ${target}"

        MISSING=$((MISSING + 1))
    fi
}

printf '\n'
printf '%s uninstaller\n' "${APP_NAME}"
printf '%s\n' "----------------------------------------"
printf '\n'

# Refuse to uninstall while GitPanel is running.
if command -v pgrep >/dev/null 2>&1; then
    if pgrep -u "${EUID}" -x "${BINARY_NAME}" \
        >/dev/null 2>&1; then

        error "Close GitPanel before uninstalling."
    fi
fi

printf 'The following files will be removed:\n'
printf '  %s\n' "${BINARY_TARGET}"
printf '  %s\n' "${DESKTOP_TARGET}"
printf '  %s\n' "${ICON_TARGET}"

printf '\n'

if [[ "${PURGE}" == true ]]; then
    warning "Configuration and repository history will also be removed."

    printf '  %s\n' "${CONFIG_TARGET}"
else
    info "User configuration will be preserved."
fi

printf '\n'

# Request confirmation unless explicitly skipped.
if [[ "${ASSUME_YES}" != true ]]; then
    if ! read -r -p "Continue uninstalling GitPanel? [y/N] " response; then
        info "Uninstallation cancelled."
        exit 0
    fi

    case "${response}" in
        y|Y|yes|YES)
            ;;

        *)
            info "Uninstallation cancelled."
            exit 0
            ;;
    esac
fi

printf '\n'

# Remove installed application files.
info "Removing executable..."
remove_file "${BINARY_TARGET}"

info "Removing desktop entry..."
remove_file "${DESKTOP_TARGET}"

info "Removing application icon..."
remove_file "${ICON_TARGET}"

# Optionally remove user configuration.
if [[ "${PURGE}" == true ]]; then
    info "Removing user configuration..."

    remove_file "${CONFIG_TARGET}"

    # Remove the directory only when empty.
    rmdir -- "${CONFIG_HOME}/gitpanel" 2>/dev/null || true
fi

# Refresh desktop database.
if command -v update-desktop-database >/dev/null 2>&1 \
    && [[ -d "${APPLICATIONS_DIR}" ]]; then

    info "Updating desktop database..."

    if update-desktop-database "${APPLICATIONS_DIR}"; then
        success "Desktop database updated."
    else
        warning "Unable to update desktop database."
    fi
fi

# Refresh icon cache when available.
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

printf '\n'
printf '%s\n' "----------------------------------------"
printf '\033[1;32mUninstallation completed successfully.\033[0m\n'
printf '%s\n' "----------------------------------------"
printf '\n'

printf 'Files removed: %s\n' "${REMOVED}"
printf 'Already missing: %s\n' "${MISSING}"

if [[ "${PURGE}" == true ]]; then
    printf 'Configuration: Removed\n'
else
    printf 'Configuration: Preserved\n'
fi

printf 'Git repositories: Untouched\n'
printf 'Source repository: Untouched\n'

printf '\n'
