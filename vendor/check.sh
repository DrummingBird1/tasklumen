#!/usr/bin/env bash
# Compares the patched crates in this folder with the published ones plus our patches.
#
#   vendor/check.sh          fails if a copy differs from "published crate + patches"
#   vendor/check.sh --write  rebuilds the copies, after the version in crates.txt or a patch changed
#   vendor/check.sh --save   rewrites the last patch of each crate, after its copy was edited
set -euo pipefail
cd "$(dirname "$0")"

mode=${1:---check}
case "$mode" in --check | --write | --save) ;; *)
    echo "usage: $0 [--check | --write | --save]" >&2
    exit 2
    ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
status=0

while read -r name version sha256 || [ -n "$name" ]; do
    case "$name" in '' | '#'*) continue ;; esac

    archive="$work/$name.crate"
    curl --fail --silent --show-error --location --retry 3 --output "$archive" \
        "https://static.crates.io/crates/$name/$name-$version.crate"
    echo "$sha256  $archive" | sha256sum --check --quiet -
    tar -xzf "$archive" -C "$work"
    mkdir "$work/$name"
    published="$work/$name/a"
    mv "$work/$name-$version" "$published"
    # Not used by a dependency, and security scanners would read the lock file as ours.
    rm -f "$published/Cargo.lock" "$published/Cargo.toml.orig"

    patches=("patches/$name"/*.patch)
    last=${patches[${#patches[@]} - 1]}
    for change in "${patches[@]}"; do
        if [ "$mode" = --save ] && [ "$change" = "$last" ]; then continue; fi
        patch --directory="$published" --strip=1 --silent --no-backup-if-mismatch --fuzz=0 < "$change"
    done

    case "$mode" in
        --save)
            cp -r "$name" "$work/$name/b"
            # Without time stamps, so that the file changes only when the code does.
            (cd "$work/$name" && LC_ALL=C diff -ruN a b || true) |
                sed -E '/^diff -ruN /d; s/^((---|\+\+\+) [^\t]+)\t.*/\1/' > "$last"
            echo "$name $version: saved to $last"
            ;;
        --write)
            rm -rf "${name:?}"
            cp -r "$published" "$name"
            echo "$name $version: written"
            ;;
        *)
            if diff --recursive "$published" "$name"; then
                echo "$name $version: matches"
            else
                echo "$name $version: differs from the published crate plus patches" >&2
                status=1
            fi
            ;;
    esac
done < crates.txt
exit "$status"
