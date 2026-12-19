#!/usr/bin/env bash
# Build Genshin Helper for Linux and install it for the current user:
#   binaries  -> ~/.local/lib/genshin-helper/ (GenshinHelper, GenshinHelperHost)
#   Firefox   -> ~/.mozilla/native-messaging-hosts/com.genshinhelper.host.json
# Assets are compiled into the binaries; map data is fetched on first start into
# ~/.local/share/genshin-helper/data (or run `GenshinHelper --sync-data`).
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
lib_dir="${GH_INSTALL_DIR:-$HOME/.local/lib/genshin-helper}"
nm_dir="$HOME/.mozilla/native-messaging-hosts"
host_name="com.genshinhelper.host"

cargo build --release --manifest-path "$repo/rust/Cargo.toml" -p gh-app -p gh-host
target_dir="$(cargo metadata --format-version 1 --no-deps --manifest-path "$repo/rust/Cargo.toml" |
    python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"

mkdir -p "$lib_dir" "$nm_dir"
for bin in GenshinHelper GenshinHelperHost; do
    # Copy then rename, so a running instance keeps its old file instead of crashing.
    install -m 755 "$target_dir/release/$bin" "$lib_dir/.$bin.new"
    mv -f "$lib_dir/.$bin.new" "$lib_dir/$bin"
done

python3 - "$repo/installer/native_host_manifest.firefox.json" "$lib_dir/GenshinHelperHost" \
    "$nm_dir/$host_name.json" <<'EOF'
import json, sys
src, host_path, dest = sys.argv[1:]
manifest = json.load(open(src, encoding="utf-8"))
manifest["path"] = host_path  # Firefox on Linux requires an absolute path.
with open(dest, "w", encoding="utf-8") as f:
    json.dump(manifest, f, indent=2)
    f.write("\n")
EOF

echo "Installed to $lib_dir"
echo "Firefox native host: $nm_dir/$host_name.json"
echo "Start the app with: $lib_dir/GenshinHelper"
