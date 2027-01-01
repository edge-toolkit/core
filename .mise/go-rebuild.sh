#!/usr/bin/env sh
# Rebuild a prebuilt Go tool in place with this repository's Go and the dependency versions in `.mise/go/<name>/`.
#
# A release binary carries the Go standard library and the modules it was built with, so an advisory in either stays
# until its project releases again. Each tool's source is taken unmodified, at the version mise installed, through
# `.mise/go/<name>/go.mod`, whose requirements hold the patched modules and whose go.sum pins every one of them.
#
# Usage, as a tool's `postinstall`: go-rebuild.sh <name> <binary> [<version variable>=<version prefix>]
#
# The build tags, cgo and FIPS settings and `-X` values are copied from the release binary, so the rebuild behaves as
# the release does: k3d, for one, takes its default k3s version from a `-X`. A release built with `-trimpath` records no
# `-X`, so a tool that needs one for its version names the variable, with `v` after the `=` when the release prints one.
#
# Without the lockfile beside this script, a `latest` tool can be newer than its module here, so the release binary
# stays as it is. It does too without `.mise/go/`, which `Dockerfile.nanoserver` leaves out to skip the builds.
#
# Only go and, for crane, coreutils are used here, as the other [tools] entries may not be installed yet.
#
# GO_REBUILD_CACHE names a directory, relative to the repository root, of binaries built by an earlier run. One built
# with the same arguments is installed as it is, and one built here is added, with its arguments beside it. Whoever
# sets it has to empty the directory when the lockfile, a module or this script changes.
set -eu

# Remove the two other binaries in crane's archive, which nothing here runs.
drop_unused() {
  if [ "$name" = crane ]; then
    for unused in gcrane krane; do
      coreutils rm -f "$MISE_TOOL_INSTALL_PATH/$unused" "$MISE_TOOL_INSTALL_PATH/$unused.exe"
    done
  fi
}

name=$1
cd "$(dirname "$0")"
if [ ! -f mise.lock ] || [ ! -d go ]; then
  echo "go-rebuild: no lockfile and modules here for $name, so its release binary is kept"
  exit 0
fi
# Try the `.exe` name first.
# Git for Windows' sh finds `goawk.exe` when asked for `goawk`, and go does not:
#   GetFileAttributesEx C:\i\goawk-dzaceemh/goawk: The system cannot find the file specified.
# seen at https://github.com/edge-toolkit/core/actions/runs/53057831757/job/164295273832.
bin="$MISE_TOOL_INSTALL_PATH/$2.exe"
if [ ! -f "$bin" ]; then
  bin="$MISE_TOOL_INSTALL_PATH/$2"
fi
if [ ! -f "$bin" ]; then
  echo "go-rebuild: $name has no $2 in $MISE_TOOL_INSTALL_PATH" >&2
  exit 1
fi

built="${GO_REBUILD_CACHE:+$PWD/../$GO_REBUILD_CACHE/$name}"
if [ -n "$built" ] && [ -f "$built.args" ]; then
  read -r built_args <"$built.args"
  if [ "$built_args" = "$*" ]; then
    cp "$built" "$bin"
    drop_unused
    exit 0
  fi
fi

info=$(go version -m "$bin")
cgo=0
fips=off
tags=
stamps="${3:+-X ${3}$MISE_TOOL_VERSION}"
newline="
"
saved_ifs=$IFS
IFS=$newline
for line in $info; do
  case $line in
  # Go adds this tag itself when GOFIPS140 is set.
  *-tags=fips140*) ;;
  *-tags=*) tags=${line#*-tags=} ;;
  *GOFIPS140=*) fips=${line#*GOFIPS140=} ;;
  *CGO_ENABLED=*) cgo=${line#*CGO_ENABLED=} ;;
  *-ldflags=*)
    IFS=" "
    for word in ${line#*-ldflags=}; do
      word=${word%\"}
      case $word in
      -X=*) stamps="$stamps -X ${word#-X=}" ;;
      -*) ;;
      *=*) stamps="$stamps -X $word" ;;
      esac
    done
    IFS=$newline
    ;;
  esac
done
IFS=$saved_ifs

export CGO_ENABLED="$cgo" GOFIPS140="$fips" GOFLAGS=-mod=readonly GOTOOLCHAIN=local GOWORK=off
cd "go/$name"
module=$(go list -f '{{.ImportPath}} {{.Module.Version}}' tool)
version=${module#* }
if [ "$version" != "v$MISE_TOOL_VERSION" ]; then
  echo "go-rebuild: .mise/go/$name holds $version, not v$MISE_TOOL_VERSION; run mise run lock-go-overrides" >&2
  exit 1
fi
go build -trimpath -tags "$tags" -ldflags "-s -w $stamps" -o "$bin" "${module% *}"
drop_unused
if [ -n "$built" ]; then
  mkdir -p "$(dirname "$built")"
  cp "$bin" "$built"
  echo "$*" >"$built.args"
fi
