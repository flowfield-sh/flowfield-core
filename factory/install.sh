#!/bin/sh
# The installer and the CLI updater use the same release format.
set -eu
umask 077
export LC_ALL=C

fail() { printf 'Flowfield: %s\n' "$*" >&2; exit 1; }
fetch() {
    if [ -n "${FLOWFIELD_DIST_DIR:-}" ]; then
        cp "$FLOWFIELD_DIST_DIR/${1##*/}" "$2"
    else
        curl -q --proto '=https' --proto-redir '=https' -fsSL --connect-timeout 5 \
            --max-time "$3" --max-filesize "$4" "$releases/$1" -o "$2"
    fi
}
checksum() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum < "$1"
    else
        shasum -a 256 < "$1"
    fi | awk '{print $1}'
}
valid_version() {
    printf '%s\n' "$1" | awk -F. '
    NF != 3 {exit 1}
    {for(i=1;i<=3;i++) if ($i !~ /^(0|[1-9][0-9]*)$/ || length($i)>9) exit 1}
    END {if(NR != 1) exit 1}'
}
install_flowfield() {
    releases=https://github.com/flowfield-sh/flowfield-core/releases
    mode=${1:-install}
    case "$mode" in install|check|update) ;; *) fail "unexpected argument" ;; esac
    case "$(uname -s)" in
        Darwin) os=darwin ;;
        Linux) os=linux ;;
        *) fail "supported platforms are macOS and Linux" ;;
    esac
    case "$(uname -m)" in
        arm64|aarch64) cpu=arm64 ;;
        x86_64|amd64) cpu=x86_64 ;;
        *) fail "unsupported CPU architecture" ;;
    esac
    asset=flowfield-$os-$cpu
    dir=${FLOWFIELD_INSTALL_DIR:-"$HOME/.local/bin"}
    case "$dir" in /*) ;; *) fail "FLOWFIELD_INSTALL_DIR must be an absolute path" ;; esac
    target=$dir/flowfield
    receipt=$dir/.flowfield-install
    if [ "$mode" != check ]; then
        if [ "$mode" = install ] && [ -z "${FLOWFIELD_INSTALL_DIR:-}" ]; then
            existing=$(command -v flowfield || true)
            if [ -n "$existing" ] && [ "$existing" != "$target" ]; then
                fail "found $existing. Use FLOWFIELD_INSTALL_DIR to install separately."
            fi
        fi
        mkdir -p "$dir"
        work=$(mktemp -d "$dir/.install.XXXXXXXX")
    else
        work=$(mktemp -d "${TMPDIR:-/tmp}/flowfield.XXXXXXXX")
    fi
    locked=
    trap 'rm -f "$work/manifest" "$work/binary" "$work/receipt"; rmdir "$work"; if [ -n "${locked:-}" ]; then rmdir "$dir/.flowfield-install.lock"; fi' EXIT
    trap 'exit 1' HUP INT TERM
    fetch latest/download/flowfield-manifest-v1.txt "$work/manifest" 12 16384 || fail "could not fetch the release manifest. Check your connection or use an offline distribution."
    version=$(awk 'NR==1 && NF==2 && $1=="version" {print $2}' "$work/manifest")
    valid_version "$version" || fail "invalid release version"
    digest=$(awk -v name="$asset" 'NF==2 && $2==name {print $1}' "$work/manifest")
    case "$digest" in *[!0-9a-f]*) fail "invalid checksum for $asset" ;; esac
    [ "${#digest}" -eq 64 ] || fail "missing or invalid checksum for $asset"
    if [ "$mode" = check ]; then printf '%s\n' "$version"; return; fi
    command -v sha256sum >/dev/null 2>&1 || command -v shasum >/dev/null 2>&1 || fail "install sha256sum or shasum first"
    mkdir "$dir/.flowfield-install.lock" 2>/dev/null || fail "another installation is in progress"
    locked=yes
    [ ! -L "$target" ] && [ ! -L "$receipt" ] || fail "refusing to replace a symbolic link in $dir"
    if [ -e "$target" ] || [ -e "$receipt" ] || [ "$mode" = update ]; then
        [ -f "$target" ] && [ -f "$receipt" ] || fail "unmanaged installation. Use your package manager or choose another directory."
        read -r previous old_hash < "$receipt" || fail "unreadable installation receipt"
        valid_version "$previous" && [ -n "$old_hash" ] && [ "$(checksum "$target")" = "$old_hash" ] || fail "existing installation has changed. Refusing to overwrite it."
        if [ "$previous" = "$version" ]; then
            [ "$old_hash" = "$digest" ] || fail "checksum changed for the same version"
            if [ "$mode" = update ]; then printf '%s\n' "$version"; else printf 'Flowfield %s is current.\n' "$version"; fi
            return
        fi
        awk -v a="$version" -v b="$previous" 'BEGIN {split(a,x,"[.]");split(b,y,"[.]");for(i=1;i<=3;i++) if(x[i]+0!=y[i]+0) exit !(x[i]+0>y[i]+0);exit 1}' || fail "refusing to downgrade $previous to $version"
        [ "$mode" = update ] || fail "use flowfield update to upgrade a managed installation"
    fi
    fetch "download/v$version/$asset" "$work/binary" 180 134217728
    [ "$(checksum "$work/binary")" = "$digest" ] || fail "download checksum mismatch"
    chmod 755 "$work/binary"
    [ "$("$work/binary" --version)" = "flowfield $version" ] || fail "binary version does not match the release"
    printf '%s %s\n' "$version" "$digest" > "$work/receipt"
    mv -f "$work/binary" "$target"
    mv -f "$work/receipt" "$receipt"
    if [ "$mode" = update ]; then printf '%s\n' "$version"; return; fi
    printf 'Installed Flowfield %s at %s\n' "$version" "$target"
    case ":$PATH:" in *":$dir:"*) ;; *) printf 'Add %s to your PATH or run the executable by its full path.\n' "$dir" ;; esac
}
[ "$#" -eq 0 ] || fail "run flowfield update for an existing installation"
install_flowfield install
