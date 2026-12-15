#!/bin/sh
# La parte de macOS de una release: compila, arma el zip, lo prueba y lo sube a la release
# de GitHub de la versión de Cargo.toml (vX.Y.Z), que ya tiene que existir (en borrador o
# publicada) con la parte de Windows.
#
#   sh tools/release-mac.sh              compila, empaqueta, prueba y sube
#   sh tools/release-mac.sh --sin-subir  solo deja el zip en target/release-mac
#
# El zip (lucqa-vX.Y.Z-macos-<arquitectura>.zip) lleva la carpeta lucqa-vX.Y.Z con
# lucqa-term.app (con lucqa dentro), instalar.sh y desinstalar.sh: quien lo baja hace
# `sh instalar.sh` dentro y queda instalado sin compilar. También se añade su línea a
# SHA256SUMS.txt de la release.
#
# Hace falta: Rust, y para subir, gh con sesión iniciada (gh auth login).
set -eu
cd "$(dirname "$0")/.."

upload=1
for a in "$@"; do
    case "$a" in
        --sin-subir) upload=0 ;;
        *) echo "uso: sh tools/release-mac.sh [--sin-subir]" >&2; exit 2 ;;
    esac
done

[ "$(uname)" = Darwin ] || { echo "release-mac.sh es para macOS" >&2; exit 1; }

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
arch=$(uname -m) # arm64 (Apple Silicon) o x86_64 (Intel): el del Mac que compila
name="lucqa-$tag-macos-$arch"

# Lo que se sube es lo que hay en el repositorio: nada sin guardar en git.
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo "hay cambios sin commitear: la release se compila desde un árbol limpio" >&2
    exit 1
fi
if [ "$upload" = 1 ]; then
    command -v gh >/dev/null || { echo "falta gh (brew install gh)" >&2; exit 1; }
    gh release view "$tag" >/dev/null 2>&1 || {
        echo "no existe la release $tag en GitHub: créala antes (con la parte de Windows)" >&2
        exit 1
    }
fi

echo "== $name, desde $(git rev-parse --short HEAD)"
out="target/release-mac"
dir="$out/lucqa-$tag"
rm -rf "$out"
mkdir -p "$dir"
sh tools/instalar.sh --paquete "$dir"
cp tools/instalar.sh tools/desinstalar.sh "$dir/"

# Prueba de humo con los binarios del paquete, en una carpeta de usuario aparte (no toca
# tu historial ni tu sesión): la shell sola y la terminal en modo de prueba.
# Ruta absoluta: la prueba de la terminal se ejecuta desde otra carpeta (cd "$tmp").
bin="$(cd "$dir/lucqa-term.app/Contents/MacOS" && pwd)"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/home"
got=$("$bin/lucqa" --version)
[ "$got" = "lucqa $version" ] || { echo "el binario dice '$got', no 'lucqa $version'" >&2; exit 1; }
# Lo que se espera ver (prueba-42) no es lo que se teclea: no vale la línea de la orden.
got=$(HOME="$tmp/home" "$bin/lucqa" --norc -c 'echo prueba-$((40+2))')
[ "$got" = "prueba-42" ] || { echo "falló la prueba de la shell: '$got'" >&2; exit 1; }
printf 'echo prueba-$((40+2))<ENTER>\n<WAIT>\n' > "$tmp/teclas.txt"
(cd "$tmp" && HOME="$tmp/home" "$bin/lucqa-term" --test "$tmp/teclas.txt" "$tmp/salida.txt")
grep -q '^prueba-42' "$tmp/salida.txt" || { echo "falló la prueba de la terminal:" >&2; cat "$tmp/salida.txt" >&2; exit 1; }
codesign --verify "$dir/lucqa-term.app" || { echo "la firma local del paquete no es válida" >&2; exit 1; }
echo "pruebas: bien"

# ditto guarda los permisos, los enlaces y la firma del paquete (zip no siempre).
(cd "$out" && ditto -c -k --keepParent "lucqa-$tag" "$name.zip")
sum=$(cd "$out" && shasum -a 256 "$name.zip")
echo "$sum"

if [ "$upload" = 0 ]; then
    echo "listo (sin subir): $out/$name.zip"
    exit 0
fi

gh release upload "$tag" "$out/$name.zip" --clobber
# SHA256SUMS.txt: el de la release, sin una línea anterior de este zip, más la nueva.
gh release download "$tag" -p SHA256SUMS.txt -D "$tmp" --clobber 2>/dev/null || : > "$tmp/SHA256SUMS.txt"
grep -v "  $name.zip\$" "$tmp/SHA256SUMS.txt" > "$tmp/sums" || true
echo "$sum" >> "$tmp/sums"
mv "$tmp/sums" "$tmp/SHA256SUMS.txt"
gh release upload "$tag" "$tmp/SHA256SUMS.txt" --clobber
echo "subido a $tag: $name.zip y SHA256SUMS.txt"
