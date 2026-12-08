#!/bin/bash
# Makes Hex.app, and a .zip or a .dmg of it, from this checkout, on a Mac.
#
#   scripts/macos/make-app.sh [options]
#
#   --arch arm64|x64|universal   what to build for, the Mac running this by default. universal publishes both and joins
#                                the programs and libraries with lipo.
#   --out DIR                    where Hex.app and its packages are made, artifacts/macos in this checkout by default.
#   --identity NAME              the signing identity, "Developer ID Application: Name (TEAMID)" for a Hex to hand out
#                                (hardened runtime, secure timestamp, the entitlements in Hex.entitlements). "-" is the
#                                default: an ad hoc signature, which a Mac accepts for the one it was made on.
#   --identity-local NAME        sign with a stable identity in the login keychain for testing on this Mac.
#                                No timestamp, hardened runtime, or notarization. See docs/macos-signing.md.
#   --zip                        also Hex-<version>-macos-<arch>.zip (a ditto archive, what Finder makes).
#   --dmg                        also Hex-<version>-macos-<arch>.dmg with Hex.app and a link to Applications.
#   --notary-profile NAME        submit the zip or dmg to Apple's notary service with the stored credentials
#                                `xcrun notarytool store-credentials NAME` made, wait, and staple the ticket. Only with
#                                a Developer ID --identity. Nothing is sent anywhere without this.
#   --notary-key FILE --notary-key-id ID --notary-issuer ID
#                                the same with an App Store Connect API key (the .p8 file) instead of a stored profile,
#                                what a build on a machine nobody logs into uses. The app is notarized and stapled
#                                before the zip and the dmg are made from it, the dmg is notarized and stapled too.
#   --skip-publish               use the publish output of an earlier run in the out folder.
#   --bundle-id ID               the CFBundleIdentifier. Defaults to com.bogzxo.hex or com.bogzxo.hex.dev by channel.
#   --channel dev                the nightly's channel (dotnet publish -p:HexChannel=dev, with its own icon).
#   -- ARGS                      the rest goes to dotnet publish.
#
# HORIZON_ROOT=/path/to/horizon (the engine checkout) builds against that engine, as the release builds do from a clean
# checkout of the exact commits. Without it the workspace's Directory.Build.props, or the engine cloned in hex/horizon, is used.
#
# What the bundle is (docs/macos-app.md has the reasons):
#   Hex.app/Contents/MacOS/Hex            the native executable (Native AOT, no .NET on the Mac needed)
#   Hex.app/Contents/MacOS/*.dylib        the libraries it loads by name next to itself (SDL, MoltenVK, Skia, slang, ...)
#   Hex.app/Contents/Resources/           Assets, shaders and everything else that isn't code, and Hex.icns
#   Hex.app/Contents/Info.plist
# Nothing is ever written inside it, settings and data are in ~/Library/Application Support/Hex.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
arch=""
out="$repo/artifacts/macos"
identity="-"
local_identity=""
identity_specified=0
zip=0; dmg=0; skip=0
notary=""; notary_key=""; notary_key_id=""; notary_issuer=""
bundle_id=""
channel=""
extra=()

while [ $# -gt 0 ]; do
    case "$1" in
        --arch) arch="$2"; shift 2 ;;
        --out) out="$2"; shift 2 ;;
        --identity) identity="$2"; identity_specified=1; shift 2 ;;
        --identity-local) local_identity="${2:?--identity-local needs an identity name}"; shift 2 ;;
        --zip) zip=1; shift ;;
        --dmg) dmg=1; shift ;;
        --notary-profile) notary="$2"; shift 2 ;;
        --notary-key) notary_key="$2"; shift 2 ;;
        --notary-key-id) notary_key_id="$2"; shift 2 ;;
        --notary-issuer) notary_issuer="$2"; shift 2 ;;
        --skip-publish) skip=1; shift ;;
        --bundle-id) bundle_id="${2:?--bundle-id needs an identifier}"; shift 2 ;;
        --channel) channel="$2"; shift 2 ;;
        --) shift; extra=("$@"); break ;;
        -h|--help) sed -n '2,34p' "$0"; exit 0 ;;
        *) echo "make-app.sh: what is $1? (--help)" >&2; exit 2 ;;
    esac
done

if [ "$(uname -s)" != "Darwin" ]; then
    echo "make-app.sh makes a macOS app, run it on a Mac" >&2
    exit 1
fi
if [ -n "$local_identity" ] && [ "$identity_specified" = 1 ]; then
    echo "make-app.sh: choose either --identity or --identity-local" >&2
    exit 2
fi
if { [ -n "$notary" ] || [ -n "$notary_key" ]; } && [ "$identity" = "-" ]; then
    echo "make-app.sh: notarizing needs a Developer ID --identity" >&2
    exit 2
fi
if [ -z "$bundle_id" ]; then
    bundle_id="com.bogzxo.hex"
    if [ "$channel" = "dev" ]; then
        bundle_id="$bundle_id.dev"
    fi
fi
case "$bundle_id" in
    ''|*[!a-zA-Z0-9.-]*) echo "make-app.sh: invalid bundle identifier" >&2; exit 2 ;;
esac
local_fingerprint=""
if [ -n "$local_identity" ]; then
    local_fingerprint="$(bash "$here/make-signing-identity.sh" --fingerprint "$local_identity")"
fi
if [ -n "$notary_key" ] && { [ -z "$notary_key_id" ] || [ -z "$notary_issuer" ]; }; then
    echo "make-app.sh: --notary-key needs --notary-key-id and --notary-issuer" >&2
    exit 2
fi

host_arch="$(uname -m)"; [ "$host_arch" = "x86_64" ] && host_arch="x64"
[ -z "$arch" ] && arch="$host_arch"
case "$arch" in arm64|x64|universal) ;; *) echo "make-app.sh: --arch is arm64, x64 or universal" >&2; exit 2 ;; esac

xcode_major="$(xcodebuild -version 2>/dev/null | awk '/^Xcode / { split($2, version, "."); print version[1] }' || true)"
case "$xcode_major" in
    ''|*[!0-9]*) xcode_major=0 ;;
esac
if [ "$xcode_major" -ge 26 ] && ! xcodebuild -checkFirstLaunchStatus >/dev/null; then
    echo "make-app.sh: Xcode setup is incomplete. Run xcodebuild -runFirstLaunch, then retry." >&2
    exit 1
fi

# .NET is where the installer puts it, a shell started from the Finder or ssh may not have it on the PATH
for dir in /usr/local/share/dotnet "$HOME/.dotnet" /opt/homebrew/bin; do
    [ -x "$dir/dotnet" ] && export PATH="$dir:$PATH"
done
command -v dotnet >/dev/null || { echo "make-app.sh: no dotnet on the PATH" >&2; exit 1; }
export DOTNET_NOLOGO=1 DOTNET_CLI_TELEMETRY_OPTOUT=1 MSBUILDDISABLENODEREUSE=1

version="$(sed -n 's|.*<Version>\(.*\)</Version>.*|\1|p' "$repo/Directory.Build.props" | head -1)"
[ -n "$version" ] || { echo "make-app.sh: no <Version> in Directory.Build.props" >&2; exit 1; }
project="$repo/Hex/Hex.csproj"

props=()
if [ -n "${HORIZON_ROOT:-}" ]; then
    root="${HORIZON_ROOT%/}/"
    props+=("-p:HorizonRoot=$root" "-p:HidlRoot=${root}Horizon.HIDL/")
fi
[ -n "$channel" ] && props+=("-p:HexChannel=$channel")

mkdir -p "$out"
out="$(cd "$out" && pwd)"
work="$out/work"

remove_output() {
    if [ -e "$1" ] || [ -L "$1" ]; then
        rm -R -- "$1"
    fi
}

publish() {
    local rid="$1" dest="$work/publish-$1"
    if [ "$skip" = 1 ] && [ -x "$dest/Hex" ]; then
        echo "== using the publish of $rid in $dest"
        return
    fi
    echo "== dotnet publish $rid"
    remove_output "$dest"
    dotnet publish "$project" -c Release -r "osx-$rid" ${props[@]+"${props[@]}"} ${extra[@]+"${extra[@]}"} -o "$dest" \
        -nr:false -p:DebugType=none -p:DebugSymbols=false

    local notebooks_proj="$repo/Hex.Modules/Hex.Notebooks.Render/Hex.Notebooks.Render.csproj"
    if [ -f "$notebooks_proj" ]; then
        echo "== dotnet publish Hex.Notebooks.Render $rid"
        dotnet publish "$notebooks_proj" -c Release -r "osx-$rid" ${props[@]+"${props[@]}"} -o "$dest/modules" \
            -nr:false -p:DebugType=none -p:DebugSymbols=false
        remove_output "$dest"/modules/*.pdb "$dest"/modules/*.dSYM
        for modlib in "$dest"/modules/*.dylib; do
            [ -e "$modlib" ] || continue
            local modbase="${modlib##*/}"
            if [ -f "$dest/$modbase" ]; then
                rm -f "$modlib"
            fi
        done
    fi
}

archs=("$arch"); [ "$arch" = "universal" ] && archs=(arm64 x64)
for rid in "${archs[@]}"; do publish "$rid"; done

# The folder the bundle is made from: code (the executable and the libraries) apart from what isn't code
stage="$work/stage"
remove_output "$stage"
mkdir -p "$stage/code" "$stage/resources"

first="$work/publish-${archs[0]}"
for path in "$first"/*; do
    name="$(basename "$path")"
    case "$name" in
        Hex|*.dylib)
            if [ "$arch" = "universal" ]; then
                other="$work/publish-${archs[1]}/$name"
                if [ -f "$other" ] && ! lipo -info "$path" 2>/dev/null | grep -q "Architectures in the fat file"; then
                    lipo -create "$path" "$other" -output "$stage/code/$name" 2>/dev/null || cp "$path" "$stage/code/$name"
                else
                    cp "$path" "$stage/code/$name"
                fi
            else
                cp "$path" "$stage/code/$name"
            fi ;;
        *.pdb|*.dSYM) ;;
        modules)
            if [ -d "$path" ]; then
                for modpath in "$path"/*; do
                    [ -e "$modpath" ] || continue
                    modname="$(basename "$modpath")"
                    case "$modname" in
                        *.dylib)
                            mkdir -p "$stage/code/modules"
                            if [ "$arch" = "universal" ]; then
                                other="$work/publish-${archs[1]}/modules/$modname"
                                if [ -f "$other" ] && ! lipo -info "$modpath" 2>/dev/null | grep -q "Architectures in the fat file"; then
                                    lipo -create "$modpath" "$other" -output "$stage/code/modules/$modname" 2>/dev/null || cp "$modpath" "$stage/code/modules/$modname"
                                else
                                    cp "$modpath" "$stage/code/modules/$modname"
                                fi
                            else
                                cp "$modpath" "$stage/code/modules/$modname"
                            fi ;;
                        *.pdb|*.dSYM) ;;
                        *)
                            mkdir -p "$stage/resources/modules"
                            cp -R "$modpath" "$stage/resources/modules/$modname" ;;
                    esac
                done
            fi ;;
        *) cp -R "$path" "$stage/resources/$name" ;;
    esac
done

app="$out/Hex.app"
echo "== $app"
remove_output "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -R "$stage/code/." "$app/Contents/MacOS/"
cp -R "$stage/resources/." "$app/Contents/Resources/"
chmod +x "$app/Contents/MacOS/Hex"

# Service Management finds the agent by filename. Keep the old plist in custom bundles for unregistration.
launch_agents="$app/Contents/Library/LaunchAgents"
resident_label="$bundle_id.resident"
legacy_label="com.bogzxo.hex.resident"
mkdir -p "$launch_agents"
write_resident_plist() {
    sed -e "s|@LABEL@|$1|" "$here/bundle/LaunchAgents/resident.plist.in" > "$launch_agents/$1.plist"
}
write_resident_plist "$resident_label"
if [ "$resident_label" != "$legacy_label" ]; then
    write_resident_plist "$legacy_label"
fi

# The icon: the PNG Hex has, as the sizes an .icns holds
png="$app/Contents/Resources/Assets/hex_icon.png"
[ "$channel" = "dev" ] && png="$app/Contents/Resources/Assets/hex_icon_dev.png"
icons="$work/Hex.iconset"
remove_output "$icons"; mkdir -p "$icons"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$png" --out "$icons/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$png" --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Hex.icns"

# Xcode 26 and later can compile layered icons. Older build hosts still package the existing .icns.
asset_icon="Hex"
[ "$channel" = "dev" ] && asset_icon="HexDev"
if [ "$xcode_major" -ge 26 ]; then
    icon_output="$(mktemp -d "$work/icon-assets.XXXXXX")"
    clean_icon_output() {
        rm -f "$icon_output/Assets.car" "$icon_output/$asset_icon.icns" "$icon_output/Info.plist"
        rmdir "$icon_output"
    }
    trap clean_icon_output EXIT
    xcrun actool --compile "$icon_output" --platform macosx --target-device mac --minimum-deployment-target 26.0 \
        --app-icon "$asset_icon" --output-partial-info-plist "$icon_output/Info.plist" \
        --errors --warnings "$repo/Assets/macos/$asset_icon.icon"
    mv "$icon_output/Assets.car" "$app/Contents/Resources/Assets.car"
    clean_icon_output
    trap - EXIT
fi

# The oldest macOS the executable says it runs on
min="$(vtool -show-build "$app/Contents/MacOS/Hex" 2>/dev/null | awk '/minos/ {print $2; exit}')"
[ -n "$min" ] || min="13.0"
build="${version}"
sed -e "s|@BUNDLE_ID@|$bundle_id|" -e "s|@VERSION@|$version|" -e "s|@BUILD@|$build|" -e "s|@MIN_MACOS@|$min|" \
    "$here/Info.plist.in" > "$app/Contents/Info.plist"
if [ -f "$app/Contents/Resources/Assets.car" ]; then
    plutil -insert CFBundleIconName -string "$asset_icon" "$app/Contents/Info.plist"
fi
printf 'APPL????' > "$app/Contents/PkgInfo"
plutil -lint "$app/Contents/Info.plist" >/dev/null

# Sign the nested code before the app. Local signing deliberately leaves hardened runtime off.
sign() {
    if [ -n "$local_fingerprint" ]; then
        codesign --force --sign "$local_fingerprint" --timestamp=none "$@"
    elif [ "$identity" = "-" ]; then
        codesign --force --sign - "$@"
    else
        codesign --force --sign "$identity" --options runtime --timestamp --entitlements "$here/Hex.entitlements" "$@"
    fi
}
echo "== signing (${local_identity:-$identity})"
for lib in "$app"/Contents/MacOS/modules/*.dylib; do [ -e "$lib" ] && sign "$lib"; done
for lib in "$app"/Contents/MacOS/*.dylib; do [ -e "$lib" ] && sign "$lib"; done
sign "$app/Contents/MacOS/Hex"
if [ -n "$local_fingerprint" ]; then
    sign -r="designated => identifier \"$bundle_id\" and certificate leaf = H\"$local_fingerprint\"" "$app"
else
    sign "$app"
fi
codesign --verify --deep --strict --verbose=2 "$app"

# Apple's notary service: the app goes first, in a zip, and its ticket is stapled into it, so the zip and the dmg made
# from it afterwards have the ticket with them (a zip made before would not)
notarizing=0
{ [ -n "$notary" ] || [ -n "$notary_key" ]; } && notarizing=1
notarize() {
    local what="$1" log="$work/notary.log"
    echo "== notarizing $what (Apple's notary service)"
    if [ -n "$notary" ]; then
        xcrun notarytool submit "$what" --keychain-profile "$notary" --wait | tee "$log"
    else
        xcrun notarytool submit "$what" --key "$notary_key" --key-id "$notary_key_id" --issuer "$notary_issuer" --wait | tee "$log"
    fi
    # notarytool says how it went, and can exit 0 on a package Apple turned down
    grep -q "status: Accepted" "$log" || { echo "make-app.sh: Apple did not accept $what" >&2; exit 1; }
}
if [ "$notarizing" = 1 ]; then
    ditto -c -k --sequesterRsrc --keepParent "$app" "$work/notarize.zip"
    notarize "$work/notarize.zip"
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
fi

name="Hex-$version-macos-$arch"
package=""
if [ "$zip" = 1 ]; then
    package="$out/$name.zip"
    rm -f "$package"
    ditto -c -k --sequesterRsrc --keepParent "$app" "$package"
    echo "== $package"
fi
if [ "$dmg" = 1 ]; then
    package="$out/$name.dmg"
    rm -f "$package"
    dmgroot="$work/dmg"
    remove_output "$dmgroot"; mkdir -p "$dmgroot"
    cp -R "$app" "$dmgroot/Hex.app"
    ln -s /Applications "$dmgroot/Applications"
    hdiutil create -quiet -volname "Hex $version" -srcfolder "$dmgroot" -fs HFS+ -format UDZO "$package"
    if [ -n "$local_fingerprint" ]; then
        sign "$package"
    elif [ "$identity" != "-" ]; then
        codesign --force --sign "$identity" --timestamp "$package"
    fi
    echo "== $package"
    if [ "$notarizing" = 1 ]; then
        notarize "$package"
        xcrun stapler staple "$package"
    fi
fi

echo "Hex $version for $arch: $app"
