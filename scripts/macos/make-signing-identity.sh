#!/bin/bash
# Create a local code-signing identity in the current user's login keychain.
# Use --fingerprint to look up an existing trusted identity without modifying the keychain.
set -euo pipefail

lookup_only=0
if [ "${1:-}" = "--fingerprint" ]; then
    lookup_only=1
    shift
fi
if [ "$#" -gt 1 ]; then
    echo "Usage: $0 [--fingerprint] [identity name]" >&2
    exit 2
fi
name="${1:-Hex Local}"
case "$name" in
    *[!a-zA-Z0-9._\ -]*) echo "Use letters, numbers, spaces, periods, underscores or hyphens in the identity name." >&2; exit 2 ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
    echo "Run this script on the Mac that will sign Hex." >&2
    exit 1
fi

keychain="$HOME/Library/Keychains/login.keychain-db"
if [ ! -f "$keychain" ]; then
    keychain="$(/usr/bin/security default-keychain -d user | sed -n 's/^[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p' || true)"
fi
if [ ! -f "$keychain" ]; then
    echo "make-signing-identity.sh: could not find the login or default user keychain. Open Keychain Access and check that the login keychain exists." >&2
    exit 1
fi

find_fingerprint() {
    /usr/bin/security find-identity -v -p codesigning "$keychain" | awk -v wanted="$name" '
        $1 ~ /^[0-9]+[)]$/ && $2 ~ /^[0-9a-fA-F]+$/ && length($2) == 40 {
            hash = $2
            sub(/^[^"]*"/, "")
            sub(/"$/, "")
            if ($0 == wanted)
                print hash
        }'
}

check_unique() {
    case "$1" in
        *$'\n'*) echo "More than one valid identity is named $name in $keychain." >&2; exit 1 ;;
    esac
}

fingerprint="$(find_fingerprint)"
check_unique "$fingerprint"
if [ "$lookup_only" = 1 ]; then
    if [ -z "$fingerprint" ]; then
        echo "No valid identity named $name. Run scripts/macos/make-signing-identity.sh \"$name\" first." >&2
        exit 1
    fi
    printf '%s\n' "$fingerprint"
    exit 0
fi
if [ -n "$fingerprint" ]; then
    printf 'Using existing identity %s (%s).\n' "$name" "$fingerprint"
    exit 0
fi

# Do not replace an existing certificate. Keeping the key and certificate keeps the app's identity stable.
if /usr/bin/security find-certificate -c "$name" "$keychain" >/dev/null 2>&1; then
    echo "A certificate named $name already exists. Check its trust, expiration and private key in Keychain Access." >&2
    exit 1
fi

umask 077
tmp="$(mktemp -d "${TMPDIR:-/tmp}/hex-signing.XXXXXXXX")"
cleanup() {
    rm -f "$tmp/key.pem" "$tmp/cert.cer" "$tmp/openssl.cnf"
    rmdir "$tmp"
}
trap cleanup EXIT

cat > "$tmp/openssl.cnf" <<'EOF'
[req]
distinguished_name = subject
[subject]
[code_signing]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = codeSigning
subjectKeyIdentifier = hash
EOF
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 1825 -subj "/CN=$name" \
    -config "$tmp/openssl.cnf" -extensions code_signing -keyout "$tmp/key.pem" -outform DER -out "$tmp/cert.cer"
/usr/bin/security import "$tmp/key.pem" -t priv -k "$keychain" -x -T /usr/bin/codesign
/usr/bin/security add-trusted-cert -r trustRoot -p codeSign -k "$keychain" "$tmp/cert.cer"

fingerprint="$(find_fingerprint)"
check_unique "$fingerprint"
[ -n "$fingerprint" ] || { echo "The keychain did not report a valid code-signing identity for $name." >&2; exit 1; }
printf 'Created identity %s (%s).\n' "$name" "$fingerprint"
