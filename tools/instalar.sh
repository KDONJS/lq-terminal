#!/bin/sh
# Instala lucqa y lucqa-term en macOS para tu usuario, sin sudo (como tools/instalar.ps1):
#
#   ~/Applications/lucqa-term.app   la terminal, con lucqa dentro (Launchpad, Spotlight, Dock)
#   ~/.local/bin/lucqa, lucqa-term  enlaces para usarlas desde cualquier terminal
#
#   sh tools/instalar.sh            compila (release) e instala
#   sh tools/instalar.sh --quake    además arranca la terminal desplegable (Ctrl+º) al iniciar sesión
#   sh instalar.sh                  lo mismo desde el zip de una release, sin compilar
#   sh tools/instalar.sh --paquete DIR   solo compila y arma DIR/lucqa-term.app (lo usa release-mac.sh)
#
# Para actualizar, vuelve a ejecutarlo con lucqa-term cerrada. Lo quita tools/desinstalar.sh.
set -eu
here=$(cd "$(dirname "$0")" && pwd)

quake=0
pack=""
while [ $# -gt 0 ]; do
    case "$1" in
        --quake) quake=1 ;;
        --paquete) [ $# -ge 2 ] || { echo "uso: --paquete DIR" >&2; exit 2; }; pack=$2; shift ;;
        *) echo "uso: sh tools/instalar.sh [--quake] [--paquete DIR]" >&2; exit 2 ;;
    esac
    shift
done

[ "$(uname)" = Darwin ] || { echo "instalar.sh es para macOS (en Windows: tools/instalar.ps1)" >&2; exit 1; }

app="$HOME/Applications/lucqa-term.app"
id="io.github.kdonjs.lucqa-term"

# Desde el zip de una release el paquete ya está junto a este script: se copia, sin compilar.
# Lo bajado de internet lleva la marca de cuarentena y Gatekeeper no abriría una app sin
# firma de Apple: se le quita a la copia instalada (la firma local va dentro del paquete).
if [ -z "$pack" ] && [ -d "$here/lucqa-term.app" ]; then
    rm -rf "$app"
    mkdir -p "$HOME/Applications"
    ditto "$here/lucqa-term.app" "$app"
    xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
else # desde el código: se compila y se arma el paquete
cd "$here/.."
cargo build --release
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
if [ -n "$pack" ]; then
    mkdir -p "$pack"
    app="$(cd "$pack" && pwd)/lucqa-term.app"
fi

# El paquete: los dos binarios juntos (lucqa-term busca lucqa a su lado) y el ícono.
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/lucqa target/release/lucqa-term "$app/Contents/MacOS/"

# Ícono: el PNG de 256 px de assets/lucqa.ico, con el margen de los íconos de macOS.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
sips -s format png assets/lucqa.ico --out "$tmp/base.png" >/dev/null
sips -z 206 206 "$tmp/base.png" >/dev/null
sips -p 256 256 "$tmp/base.png" >/dev/null
set_dir="$tmp/lucqa.iconset"
mkdir "$set_dir"
for s in 16 32 128 256; do
    sips -z $s $s "$tmp/base.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z $d $d "$tmp/base.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$app/Contents/Resources/lucqa.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>lucqa-term</string>
    <key>CFBundleDisplayName</key><string>lucqa-term</string>
    <key>CFBundleExecutable</key><string>lucqa-term</string>
    <key>CFBundleIdentifier</key><string>$id</string>
    <key>CFBundleIconFile</key><string>lucqa</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# Firma local (sin certificado): Apple Silicon no ejecuta binarios sin firmar.
codesign --force --deep --sign - "$app" >/dev/null 2>&1 || true
if [ -n "$pack" ]; then
    echo "paquete: $app"
    exit 0
fi
fi # desde el código

# Enlaces en ~/.local/bin (solo se sustituyen los que son nuestros o no existen).
mkdir -p "$HOME/.local/bin"
for b in lucqa lucqa-term; do
    link="$HOME/.local/bin/$b"
    if [ -e "$link" ] && [ ! -L "$link" ]; then
        echo "aviso: $link ya existe y no es un enlace: no se toca" >&2
        continue
    fi
    ln -sfn "$app/Contents/MacOS/$b" "$link"
done
case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "aviso: ~/.local/bin no está en tu PATH; añade a ~/.zshrc:  export PATH=\"\$HOME/.local/bin:\$PATH\"" ;;
esac

# --quake: la terminal desplegable arranca al iniciar sesión (LaunchAgent).
agent="$HOME/Library/LaunchAgents/$id.quake.plist"
if [ "$quake" = 1 ]; then
    mkdir -p "$HOME/Library/LaunchAgents"
    cat > "$agent" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>$id.quake</string>
    <key>ProgramArguments</key>
    <array><string>$app/Contents/MacOS/lucqa-term</string><string>--quake</string></array>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
PLIST
    launchctl unload "$agent" 2>/dev/null || true
    launchctl load -w "$agent"
fi

echo "instalado: $app"
[ "$quake" = 1 ] && echo "modo Quake al iniciar sesión: Ctrl+º (LUCQA_QUAKE_KEY para otro atajo)"
exit 0
