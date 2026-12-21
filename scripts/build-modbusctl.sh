#!/usr/bin/env bash

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SUBMODULE="deps/otfabric/modbusctl"
SOURCE_DIR="$ROOT_DIR/$SUBMODULE"
BINARY="$SOURCE_DIR/bin/modbusctl"
# The commit the binary was built from: while the submodule stays there, nothing is built again.
STAMP="$BINARY.commit"
# From this version on, Go fetches the toolchain a module asks for when its own is older.
GO_MINIMUM_MINOR=21
GOLANG_IMAGE="${GOLANG_IMAGE:-docker.io/library/golang:1.26-alpine}"

usage() {
    cat <<'EOF'
Usage:
  build-modbusctl.sh [--container]

Builds modbusctl, the Modbus master of the end-to-end tests, from the submodule
deps/otfabric/modbusctl into its bin/modbusctl. Nothing is built while the
binary is that of the commit the submodule is at.

It builds with the Go of the host. Without one it installs the Go of the
distribution, with apt-get or dnf, as root or through sudo. Where that cannot
be done, it builds in a container of the Go image, with podman or docker.

Options:
  --container  Build in a container, whatever the host has.

Environment:
  GOLANG_IMAGE  The image of that container
                (default: docker.io/library/golang:1.26-alpine).
EOF
}

log() {
    echo "== $*"
}

die() {
    echo "ERROR: $*" >&2
    exit 1
}

have_go() {
    local version minor
    command -v go >/dev/null 2>&1 || return 1
    version="$(go env GOVERSION 2>/dev/null)" || return 1
    minor="${version#go1.}"
    minor="${minor%%[!0-9]*}"
    [[ -n "$minor" ]] && ((minor >= GO_MINIMUM_MINOR))
}

as_root() {
    if [[ "$(id -u)" -eq 0 ]]; then
        "$@"
    else
        sudo "$@"
    fi
}

install_go() {
    [[ "$(id -u)" -eq 0 ]] || command -v sudo >/dev/null 2>&1 || return 1
    if command -v apt-get >/dev/null 2>&1 && command -v dpkg >/dev/null 2>&1; then
        log "No Go here: installing golang-go with apt-get"
        as_root apt-get update &&
            as_root apt-get install -y --no-install-recommends golang-go ca-certificates
    elif command -v dnf >/dev/null 2>&1 && command -v rpm >/dev/null 2>&1; then
        log "No Go here: installing golang with dnf"
        as_root dnf install -y --setopt=install_weak_deps=False golang
    else
        return 1
    fi
}

container_engine() {
    local engine
    for engine in podman docker; do
        if command -v "$engine" >/dev/null 2>&1 && "$engine" info >/dev/null 2>&1; then
            echo "$engine"
            return 0
        fi
    done
    return 1
}

build_on_host() {
    log "Building modbusctl $VERSION with $(go env GOVERSION)"
    (cd "$SOURCE_DIR" &&
        CGO_ENABLED=0 GOTOOLCHAIN=auto \
            go build -buildvcs=false -trimpath -ldflags "$LDFLAGS" -o "$BINARY" .)
}

# The sources go in and the binary comes out with cp: a mounted folder would need a label under
# SELinux, and would leave a file of root behind with docker.
build_in_container() {
    local engine="$1" container
    log "Building modbusctl $VERSION in $GOLANG_IMAGE with $engine"
    # shellcheck disable=SC2016 # $LDFLAGS is for the shell of the container
    container="$("$engine" create \
        --env CGO_ENABLED=0 --env GOTOOLCHAIN=auto --env LDFLAGS="$LDFLAGS" "$GOLANG_IMAGE" \
        sh -c 'cd /src && go build -buildvcs=false -trimpath -ldflags "$LDFLAGS" -o /modbusctl .')"
    # shellcheck disable=SC2064 # the container to remove is the one of now
    trap "'$engine' rm --force '$container' >/dev/null 2>&1 || true" EXIT
    "$engine" cp "$SOURCE_DIR/." "$container:/src"
    "$engine" start --attach "$container"
    mkdir -p "$(dirname "$BINARY")"
    "$engine" cp "$container:/modbusctl" "$BINARY"
}

CONTAINER=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        -h | --help)
            usage
            exit 0
            ;;
        --container)
            CONTAINER=1
            ;;
        *)
            usage
            die "Unknown option: $1"
            ;;
    esac
    shift
done

command -v git >/dev/null 2>&1 || die "git is needed, for the submodule $SUBMODULE."

if [[ ! -f "$SOURCE_DIR/go.mod" ]]; then
    log "Fetching the submodule $SUBMODULE"
    git -C "$ROOT_DIR" submodule update --init "$SUBMODULE"
fi

COMMIT="$(git -C "$SOURCE_DIR" rev-parse HEAD)"
if [[ -x "$BINARY" && "$(cat "$STAMP" 2>/dev/null)" == "$COMMIT" ]]; then
    log "modbusctl is built: $BINARY"
    exit 0
fi

VERSION="$(git -C "$SOURCE_DIR" describe --tags --always)"
LDFLAGS="-s -w -X main.version=$VERSION -X main.commit=$COMMIT"

if [[ "$CONTAINER" == 0 ]] && { have_go || { install_go && have_go; }; }; then
    build_on_host
elif engine="$(container_engine)"; then
    build_in_container "$engine"
else
    die "modbusctl needs Go 1.$GO_MINIMUM_MINOR or newer, or podman or docker, to build."
fi

echo "$COMMIT" >"$STAMP"
log "Built $BINARY: $("$BINARY" version)"
