#!/usr/bin/env bash
set -euo pipefail

cd "$1"
tag="$2"
manifest="SHA256SUMS-$tag.txt"

assets=(cryo-vault-*)
if [[ ${#assets[@]} -ne 18 ]]; then
    echo "Expected 18 release binaries; found ${#assets[@]}." >&2
    exit 1
fi

for platform in macos linux windows; do
    extension=''
    if [[ "$platform" == windows ]]; then
        extension='.exe'
    fi
    for arch in x64 arm64; do
        for binary in cryo-vault cryo-vault-mcp cryo-vault-ui; do
            asset="$binary-$tag-$platform-$arch$extension"
            if [[ ! -s "$asset" ]]; then
                echo "Missing or empty release asset: $asset" >&2
                exit 1
            fi
        done
    done
done

shasum -a 256 "${assets[@]}" | LC_ALL=C sort | diff - "$manifest"
