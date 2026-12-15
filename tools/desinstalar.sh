#!/bin/sh
# Quita lo que puso tools/instalar.sh. No toca tu historial, tu ~/.lucqarc ni tus opciones.
set -eu
id="io.github.kdonjs.lucqa-term"
app="$HOME/Applications/lucqa-term.app"

agent="$HOME/Library/LaunchAgents/$id.quake.plist"
if [ -f "$agent" ]; then
    launchctl unload "$agent" 2>/dev/null || true
    rm -f "$agent"
fi
# Solo los enlaces que apuntan a nuestro paquete.
for b in lucqa lucqa-term; do
    link="$HOME/.local/bin/$b"
    if [ -L "$link" ] && [ "$(readlink "$link")" = "$app/Contents/MacOS/$b" ]; then
        rm -f "$link"
    fi
done
rm -rf "$app"
echo "desinstalado"
