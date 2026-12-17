<p align="center"><img src="assets/lucqa.svg" width="88" alt="El gatito de lucqa"></p>

<h1 align="center">lucqa</h1>

<p align="center">
  <b>Shell y terminal para Windows y macOS, ligeras y pensadas para trabajar con agentes de IA.</b><br>
  Rust sin dependencias · ~5 MB de RAM · Win32 + GDI + ConPTY en Windows · AppKit + CoreText en macOS · en español
</p>

<p align="center">
  <b>Descargar la <a href="https://github.com/KDONJS/lq-terminal/releases/tag/v0.2.0">v0.2.0</a>:</b>
  <a href="https://github.com/KDONJS/lq-terminal/releases/download/v0.2.0/lucqa-v0.2.0-windows-x64.zip">Windows (x64)</a> ·
  <a href="https://github.com/KDONJS/lq-terminal/releases/download/v0.2.0/lucqa-v0.2.0-macos-arm64.zip">macOS (Apple Silicon)</a> ·
  <a href="#requisitos">cómo instalarla</a>
</p>

![lucqa-term con cuatro pestañas: un agente trabajando, otro que espera una respuesta, otro que ya terminó y una shell con ls y el prompt "estelar"](docs/capturas/terminal.png)

> **English:** lucqa is a lightweight shell and terminal for Windows and macOS,
> written in Rust with zero dependencies (~5 MB of RAM). Its tabs know what the AI coding agent inside them is
> doing (working, waiting for you, done), show each tab's memory and processes, and reopen
> your agents in their own conversations after a restart. The docs are in Spanish.

Son dos programas:

- **`lucqa`** (`lucqa.exe` en Windows): la shell (intérprete de comandos). Funciona en
  cualquier consola: la de Windows, Terminal.app, iTerm…
- **`lucqa-term`** (`lucqa-term.exe`): la terminal, con su propia ventana. Por defecto
  ejecuta `lucqa`, que busca en su misma carpeta; también puede abrir `pwsh`, `cmd`, `zsh`
  u otro programa.

## Por qué lucqa

**Pestañas que saben en qué está tu agente.** Si trabajas con Claude Code, OpenCode u otro
agente en varias pestañas, no hace falta ir mirando una por una: el puntito de cada pestaña
dice si está **trabajando** (azul), si **te necesita** (ámbar) o si **terminó** sin que lo
vieras (verde), y Windows te avisa; al pulsar el aviso vas a esa pestaña. Funciona sin
configurar nada: lo deduce de cómo el agente anima su título.

![Barra de pestañas: Backend trabajando (azul), Base de datos esperando una respuesta (ámbar), Tests terminado (verde)](docs/capturas/estados.png)

**Cuánto gasta cada pestaña.** Con el ratón un momento encima, una pestaña enseña la memoria
y la CPU de todos sus procesos (el agente, sus Node, los servidores MCP…), cuántos son y en
qué carpeta está. Si al salir un agente quedan procesos vivos, te avisa y los puedes cerrar
desde el clic derecho.

![Ficha de una pestaña: nombre, "Trabajando · 12 s", 25 MB, 2 procesos, CPU y carpeta](docs/capturas/ficha.png)

**Vuelves donde lo dejaste.** Al cerrar la ventana se guardan las pestañas (carpeta, nombre
que les pusiste y agente) y al abrirla vuelven, cada Claude Code en **su** conversación.
También se guardan mientras trabajas: si se va la luz o el equipo se cuelga, al volver
recuperas la última.

**Ligera de verdad.** Sin Electron, sin GPU, sin crates: un `.exe` de menos de 1 MB.

| (medido en esta máquina)        | lucqa + lucqa-term | Windows Terminal | cmd.exe | PowerShell |
|---------------------------------|--------------------|------------------|---------|------------|
| RAM privada en reposo           | **~5,4 MB** (todo) | ~196 MB          | ~7 MB   | ~64 MB     |
| Arranque + `echo` + salir       | **~6 ms**          |                  | ~15 ms  | ~190 ms    |
| Tamaño                          | 878 KB + 540 KB    |                  |         |            |

**Una shell cómoda.** Editor de línea como fish (sugerencias en gris, resaltado, selección
con el ratón), Tab que entiende `git`, `cargo`, `npm`, `Makefile` o `justfile` leyendo sus archivos,
historial con contexto por carpeta, «¿quisiste decir…?», `z` para saltar a tus carpetas,
`ls`/`tree`/`du`/`grep`… sin dependencias, SSH con varios servidores, prompt con los logos de
tu proyecto e IA bajo demanda con `?` y `??`.

| Menú `▾` con Opciones | Clic derecho en una pestaña |
|---|---|
| ![Menú de la terminal con el submenú de Opciones desplegado](docs/capturas/opciones.png) | ![Menú de una pestaña: cambiar nombre, procesos y cerrar](docs/capturas/menu-pestana.png) |

## macOS (en desarrollo)

La misma shell y la misma terminal, hechas para macOS y también sin dependencias: la
ventana habla con AppKit por el runtime de Objective-C, el texto se dibuja con CoreText y
cada pestaña es un pseudoterminal de Unix (`forkpty`). El emulador (`vt.rs`) y la lógica
de las pestañas son los mismos que en Windows. Desde la v0.2.0 hay
[release](https://github.com/KDONJS/lq-terminal/releases/latest) para Apple Silicon (ver
[Requisitos](#requisitos)); también se puede [compilar e instalar](#instalar) con
`tools/instalar.sh`. Probada en macOS 26 con Apple Silicon.

![lucqa-term en macOS con cuatro pestañas: un agente trabajando, otro que espera una respuesta, otro que ya terminó y una shell con ls y el prompt "estelar"](docs/capturas/mac-terminal.png)

Las pestañas van en la barra de título, junto a los botones de la ventana, con los mismos
estados que en Windows: **azul** trabajando, **ámbar** te necesita y **verde** terminó sin
que lo vieras.

![Barra de pestañas en macOS: Backend trabajando (azul), Base de datos esperando una respuesta (ámbar), Tests terminado (verde)](docs/capturas/mac-estados.png)

![Ficha de una pestaña en macOS: "Backend", "Trabajando · 28 s", 6 MB, 3 procesos, CPU y carpeta](docs/capturas/mac-ficha.png)

| Menú `▾` con Opciones | Clic derecho en una pestaña |
|---|---|
| ![Menú de la terminal en macOS con Opciones y el submenú de la fuente desplegados](docs/capturas/mac-opciones.png) | ![Menú de una pestaña en macOS: nueva pestaña, cambiar nombre, procesos y cerrar](docs/capturas/mac-menu-pestana.png) |

**Funciona como en Windows:** la shell entera (también en Terminal.app o iTerm) y, en
`lucqa-term`:

- pestañas con el estado de su agente, ficha con memoria, procesos y CPU, cambiar el
  nombre, arrastrarlas para ordenarlas, cerrarlas con el clic central, su menú y el `▾`
  con SSH (los servidores de `~/.ssh/config`) y *Opciones* (en `~/.lucqa_opciones`);
- **avisos de macOS** cuando un agente de otra pestaña termina o te pide algo (al volver
  a lucqa-term vas a esa pestaña), aviso si al salir un agente quedan procesos vivos, y la
  insignia del Dock con el estado de la pestaña activa (`!` te necesita, `…` ocupada,
  `42%` progreso, `✕` falló);
- **sesión:** se guarda al salir y también mientras trabajas (si se va la luz, al volver
  recuperas las pestañas), y al abrir vuelven, cada Claude Code en su conversación;
- los programas de pantalla completa (vim, htop, lazygit, Claude Code) reciben el ratón y
  el foco, la salida sincronizada evita el parpadeo y el cursor toma la forma que piden;
- doble clic elige una palabra o ruta y triple clic la línea; el ratón edita la orden que
  estás escribiendo; `⌘`+clic abre rutas (`src/main.rs:42:7`) y URLs; buscar con `⌘F`;
  saltar entre órdenes con `⌘↑`/`⌘↓`; soltar archivos escribe sus rutas y pegar una
  imagen la guarda como PNG y pega su ruta;
- **paneles** (`⌘D`, `⌘⇧D`), la **lista de agentes** (`⌘⇧B`) y la **paleta de órdenes**
  (`⌘⇧P`), con los atajos de macOS (como iTerm2 para los paneles). *Recién llegados a
  macOS: aún sin probar en un Mac de verdad*;
- [modo Quake](#modo-quake-lucqa-term---quake) con un atajo global (`Ctrl+º`);
- colores de 24 bits, logos del prompt y separadores powerline, y el
  [modo de prueba](#pruebas-de-punta-a-punta).

**Aún no:** firmar el paquete con un certificado de Apple (los avisos se muestran con
`osascript` y al pulsarlos no llevan a la pestaña: hay que volver a lucqa-term) y una
release para los Mac con Intel.
Linux vendrá después (la shell ya compila para él).

Los atajos son los de macOS:

| Acción                    | macOS                                    | Windows                         |
|---------------------------|------------------------------------------|---------------------------------|
| Nueva / cerrar pestaña    | `⌘T` / `⌘W`                              | `Ctrl+Shift+T` / `Ctrl+Shift+W` |
| Cambiar de pestaña        | `Ctrl+Tab`, `⌘⇧]` / `⌘⇧[`, `⌘1`…`⌘9`     | `Ctrl+Tab` / `Ctrl+Shift+Tab`   |
| Copiar / pegar            | `⌘C` / `⌘V`                              | `Ctrl+Shift+C` / `Ctrl+V`       |
| Tamaño de letra           | `⌘+` (o `⌘=`), `⌘-`, `⌘0`                | `Ctrl` `+` / `-`, `Ctrl+0`      |
| Opciones                  | `⌘,`                                     | `Ctrl+,`                        |
| Buscar en lo que salió    | `⌘F`; `⌘G` / `⌘⇧G` siguiente / anterior  | `Ctrl+Shift+F`                  |
| Saltar entre órdenes      | `⌘↑` / `⌘↓`                              | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` |
| Ir al agente que te necesita | `⌘⇧A`                                 | `Ctrl+Shift+A`                  |
| Lista de agentes          | `⌘⇧B`                                    | `Ctrl+Shift+B`                  |
| Paleta de órdenes         | `⌘⇧P`                                    | `Ctrl+Shift+P`                  |
| Dividir a la derecha / abajo | `⌘D` / `⌘⇧D`                          | `Alt+Shift++` / `Alt+Shift+-`   |
| Cambiar de panel          | `⌘⌥` + flechas, o un clic                | `Alt` + flechas, o un clic      |
| Cerrar el panel activo    | `⌘W`                                     | `Ctrl+Shift+W`                  |
| Abrir rutas y URLs        | `⌘`+clic                                 | `Ctrl`+clic                     |
| Zoom con el ratón         | `⌘`+rueda o pellizco en el trackpad      | `Ctrl`+rueda                    |
| Modo Quake                | `Ctrl+º` (`LUCQA_QUAKE_KEY`)             | `Win+º`                         |

`Opción` no hace de `Alt`/Meta: en teclados como el español escribe `@`, `#`, `|`, `[`…

## Requisitos

- Windows 10 1809 o posterior (mejor Windows 11).
- macOS 11 o posterior (en desarrollo): probado en macOS 26 con Apple Silicon.
- Para compilar: [Rust](https://rustup.rs); en Windows, con la toolchain MSVC (la de por defecto).

**Sin compilar:** descarga el zip de la última [release](https://github.com/KDONJS/lq-terminal/releases/latest)
(ahora la [v0.2.0](https://github.com/KDONJS/lq-terminal/releases/tag/v0.2.0): [`lucqa-v0.2.0-windows-x64.zip`](https://github.com/KDONJS/lq-terminal/releases/download/v0.2.0/lucqa-v0.2.0-windows-x64.zip)),
descomprímelo y ejecuta `pwsh -ExecutionPolicy Bypass -File .\instalar.ps1` dentro de esa carpeta.
Los `.exe` no están firmados: la primera vez Windows SmartScreen puede avisar
(*Más información* → *Ejecutar de todas formas*).

**Sin compilar, en macOS (Apple Silicon):** descarga `lucqa-vX.Y.Z-macos-arm64.zip` de la
misma release (en la v0.2.0, [`lucqa-v0.2.0-macos-arm64.zip`](https://github.com/KDONJS/lq-terminal/releases/download/v0.2.0/lucqa-v0.2.0-macos-arm64.zip)), descomprímelo y ejecuta `sh instalar.sh` dentro de esa carpeta (en la
Terminal). Instala lo mismo que [desde el código](#instalar), sin compilar. El paquete no
está firmado por Apple: ábrelo con `instalar.sh` (le quita la marca de «descargado de
internet»), no con doble clic desde el zip, o macOS no lo dejará abrir.

## Contenido

- [macOS](#macos-en-desarrollo): capturas, qué funciona y atajos
- [Compilar](#compilar) e [instalar](#instalar)
- [La terminal](#la-terminal-lucqa-term): atajos, menús, opciones, agentes, modo Quake
- [La shell](#la-shell-lucqa): editor, autocompletado, historial, scripts, IA, comandos tipo Linux, SSH, temas
- [Arquitectura](#arquitectura) y [pruebas](#pruebas-de-punta-a-punta)

## Compilar

```powershell
cargo build --release
.\target\release\lucqa-term.exe      # la terminal con ventana
.\target\release\lucqa.exe           # solo la shell, en la consola actual
```

En macOS:

```sh
cargo build --release
./target/release/lucqa-term          # la terminal con ventana
./target/release/lucqa               # solo la shell, en la terminal actual
```

`lucqa-term otro-programa` abre la terminal con otro programa (`pwsh`, `cmd`, `zsh`…).

## Instalar

Para tu usuario, sin permisos de administrador (después de `cargo build --release`):

```powershell
pwsh tools\instalar.ps1               # o con -Escritorio y/o -Quake
pwsh tools\desinstalar.ps1            # lo quita todo
```

Copia los dos `.exe` a `%LOCALAPPDATA%\Programs\lucqa`, añade esa carpeta al `PATH` del
usuario (guarda el valor anterior en `path-anterior.txt`) y crea el acceso directo
**lucqa** en el menú Inicio. `-Escritorio` pone otro en el escritorio y `-Quake` arranca la
terminal desplegable (`Win+º`) al iniciar sesión. Para actualizar, vuelve a compilar y a
ejecutar `instalar.ps1` con lucqa cerrado. Desinstalar no toca tu historial ni tu `.lucqarc`.

En macOS (también para tu usuario, sin `sudo`):

```sh
sh tools/instalar.sh                  # o con --quake
sh tools/desinstalar.sh               # lo quita todo
```

Compila en modo release y crea `~/Applications/lucqa-term.app` (con `lucqa` dentro y el
gatito como ícono: sale en Launchpad, Spotlight y el Dock), firmado en local, y los enlaces
`lucqa` y `lucqa-term` en `~/.local/bin`. `--quake` arranca la terminal desplegable
(`Ctrl+º`) al iniciar sesión. Abierta desde el Finder o el Dock, la terminal toma el `PATH`
de tu shell de inicio de sesión (Homebrew, cargo…), como Terminal.app. Para actualizar,
vuelve a ejecutar `instalar.sh` con lucqa-term cerrada. Desinstalar no toca tu historial,
tu `.lucqarc` ni tus opciones.

### Publicar una release

Con la versión nueva en `Cargo.toml` ya en `master`:

1. **Windows:** `cargo build --release`, el zip `lucqa-vX.Y.Z-windows-x64.zip` (carpeta
   `lucqa-vX.Y.Z` con los dos `.exe`, `instalar.ps1` y `desinstalar.ps1`), los dos `.exe`
   sueltos y `SHA256SUMS.txt`, en una release en borrador: `gh release create vX.Y.Z --draft`.
2. **macOS**, en un Mac con Apple Silicon y el `master` al día: `sh tools/release-mac.sh`.
   Compila, arma `lucqa-vX.Y.Z-macos-arm64.zip`, lo prueba (versión, shell y terminal en
   modo de prueba, en una carpeta de usuario aparte), lo sube a esa release y añade su
   línea a `SHA256SUMS.txt`. Con `--sin-subir` solo deja el zip en `target/release-mac`.
3. Publicar el borrador.

## La terminal (`lucqa-term`)

| Acción                         | Cómo                                                    |
|--------------------------------|---------------------------------------------------------|
| Seleccionar                    | arrastrar con el ratón; doble clic: palabra o ruta; triple clic: la línea |
| Copiar / pegar                 | `Ctrl+Shift+C` / `Ctrl+V` (o `Ctrl+Shift+V`), o clic derecho (copia si hay selección, si no pega) |
| Pegar una captura              | `Win+Shift+S` (o `Impr Pant`) y luego `Ctrl+V`: se guarda como PNG y se pega su ruta |
| Desplazarse por el historial   | rueda del ratón, `Shift+RePág` / `Shift+AvPág`          |
| Zoom                           | `Ctrl` + rueda, `Ctrl` `+` / `-`, `Ctrl+0` restablece   |
| Pestañas                       | `+` o `Ctrl+Shift+T` nueva (en la misma carpeta), `×`, clic central o `Ctrl+Shift+W` cierra (con varios paneles, el activo), `Ctrl+Tab` / `Ctrl+Shift+Tab` cambian; arrastrar una pestaña la mueve; clic derecho: cambiar nombre, cerrar esta o las demás |
| Nombre de una pestaña          | doble clic en ella (o clic derecho / `▾` → *Cambiar nombre*), escribir y `Enter`; `Esc` cancela y vacío vuelve al automático. El estado que el programa pone al principio del título (la ruedita de Claude Code mientras trabaja, `✳` al terminar) se sigue viendo delante del nombre |
| Menú `▾`                       | todas las acciones con su atajo: nueva/cerrar pestaña, SSH, ir al agente que te necesita, lista de agentes, paleta, dividir en paneles, buscar, copiar, pegar, tamaño de letra y el submenú *Opciones* |
| Opciones                       | `Ctrl+,` o `▾` → *Opciones* (submenú, ver abajo)        |
| Buscar en lo que salió         | `Ctrl+Shift+F`, escribir; `Enter`/`F3`/`↑` más antiguo, `Shift+Enter`/`↓` más nuevo, `Esc` cierra |
| Abrir rutas y URLs             | `Ctrl` + clic (se subrayan al pasar con `Ctrl`): `https://…`, `src\main.rs:42:7`, `Program.cs(42,7)`, carpetas |
| Saltar entre órdenes           | `Ctrl+Shift+↑` / `Ctrl+Shift+↓`: al prompt anterior / siguiente |
| Ir al agente que te necesita   | `Ctrl+Shift+A`: a la siguiente pestaña (o panel) que pide algo (o que terminó sin verse) |
| Paneles                        | `Alt+Shift++` divide a la derecha y `Alt+Shift+-` abajo (en la misma carpeta); `Alt+flechas` o un clic cambian de panel; arrastrar la raya entre dos los redimensiona; `Ctrl+Shift+W` cierra el activo |
| Lista de agentes               | `Ctrl+Shift+B` (o `▾`, u *Opciones*): a la izquierda, los agentes de todas las pestañas y paneles, por grupos; un clic va a él |
| Paleta de órdenes              | `Ctrl+Shift+P`: escribe y salen las órdenes que encajan (sin tildes ni mayúsculas) y las pestañas por su nombre; `↑`/`↓` eligen, `Enter` ejecuta, `Esc` cierra |
| Soltar archivos                | arrastrarlos a la ventana escribe sus rutas (con comillas si llevan espacios) |
| Fuente                         | en *Opciones*, o `LUCQA_FONT="JetBrains Mono"`, `LUCQA_FONT_SIZE=12` (si no: Cascadia Mono o Consolas, 11 pt) |

- **Menús:** el de `▾` y el del clic derecho en una pestaña los dibuja la propia terminal
  (sin ventanas ni bibliotecas aparte), con su mismo aspecto: íconos, atajos en pastillas y
  submenús que se abren al pasar el ratón. Con el teclado: `↑`/`↓` eligen, `→` o `Enter`
  abren un submenú, `←` o `Esc` vuelven, y un clic fuera los cierra.
- **Opciones (`Ctrl+,`):** un submenú de `▾`; `Ctrl+,` abre el menú con él ya desplegado.
  `↑`/`↓` eligen, `←`/`→` (o un clic en `‹` `›`) cambian sin cerrarlo, `Supr` vuelve al
  valor por defecto y abajo se explica la opción elegida. Cada cambio se aplica y se guarda
  al momento.
  - *Terminal:* fuente (las de ancho fijo instaladas), tamaño de letra, altura y atajo del
    modo Quake, salida directa (`LUCQA_PASSTHROUGH`). Fuente y tamaño se ven al instante.
  - *Shell:* tema del prompt, íconos, separadores powerline y el aviso de órdenes largas.
    Se aplican en las pestañas nuevas.

  Se guardan en `%USERPROFILE%\.lucqa_opciones`, una línea `LUCQA_…=valor` por opción que
  no esté en su valor por defecto. Al arrancar, la terminal las pone en su entorno (por
  encima de las variables del sistema), así que la shell de cada pestaña las hereda.
- **Editar con el ratón:** la shell le dice a la terminal dónde está el cursor dentro de
  la orden (`OSC 133;L`). Si arrastras sobre la orden que estás escribiendo, la selección
  pasa al editor (se borra con `Retroceso`, se reemplaza escribiendo); un clic mueve el
  cursor. Fuera de esa línea, seleccionar funciona como siempre.
- **Integración con la shell (`OSC 133`):** lucqa marca dónde empieza cada prompt y la
  salida de cada orden. Con eso la terminal salta entre órdenes y le da a `??` la salida
  completa de la orden que falló, aunque ya no quepa en la pantalla (hasta 300 líneas).
- **Pegar imágenes y archivos:** con una imagen en el portapapeles (una captura de
  Recortes, `Impr Pant`, "Copiar imagen" del navegador), `Ctrl+V` la guarda en
  `%TEMP%\lucqa-capturas\captura-AAAAMMDD-HHMMSS.png` y pega su ruta, lista para dársela a
  Claude Code, a `open`, a `cp`… Las capturas de más de 7 días se borran solas. Con archivos
  copiados en el Explorador pega sus rutas. En vim y demás programas de pantalla completa
  `Ctrl+V` sigue siendo del programa (allí, `Ctrl+Shift+V`).
- **Símbolos:** lo que la fuente no tiene (☃ ✔ ★ ⚡ ⌘…) se dibuja con Segoe UI Symbol,
  centrado y a la medida de su celda, sin pisar el carácter siguiente.
- **Cursor:** los programas pueden pedir bloque, subrayado o barra (`DECSCUSR`, como vim);
  sin foco es un contorno.
- **Pestañas en la barra de título** (como Windows Terminal): cada pestaña lleva el gatito,
  su carpeta y su `×`; la activa se funde con la terminal. A la derecha, `+`, `▾` y los
  botones de minimizar, maximizar y cerrar. El hueco libre de la barra mueve la ventana
  (doble clic la maximiza; arrastrarla a un borde la ajusta). Cada pestaña es otra shell
  (unos 2 MB más: su conhost). Un punto ámbar sobre el gatito marca la que tiene una orden
  larga en marcha, uno azul el progreso y uno rojo la que falló mientras no mirabas.
  En el modo Quake la barra solo sale con dos pestañas o más.
- **Enlaces:** las rutas relativas se resuelven en la carpeta de la shell de esa pestaña
  (la shell la avisa con `OSC 9;9`). Los archivos de texto se abren en VS Code en la
  línea indicada si está instalado (`vscode://`); si no, con su programa. Para otro editor:
  `LUCQA_EDITOR="notepad++ -n{line} {file}"` (también `{col}`). También los enlaces que
  ponen los programas con `OSC 8` (Claude Code, `ls --hyperlink`…).
  **Seguridad:** un Ctrl+clic nunca ejecuta nada. Los `.exe`, `.bat`, `.ps1`, `.lnk`… se
  muestran seleccionados en el Explorador, y solo se abren URLs `http(s)`, `www.` y `mailto:`
  (otros esquemas, como `ms-msdt:`, se han usado para atacar).
- **Cada pestaña es un Job Object:** al cerrarla mueren también los procesos que lanzó
  (compilaciones, servidores de desarrollo…), en vez de quedar huérfanos. Las apps de
  ventana (`code`, `notepad`, `open`, `start`) salen del job y siguen abiertas.
- **Programas de pantalla completa** (vim, htop, lazygit, Claude Code): reciben el ratón
  (`1000`/`1002`/`1003`/`1006`; con `Mayús` se selecciona como siempre), los avisos de foco
  (`1004`) y el pegado entre corchetes (`2004`). La salida sincronizada (`2026`) evita
  el parpadeo: no se pinta un fotograma a medias.
- **Ligereza:** solo se vuelven a dibujar las filas que cambian, el historial de 10 000
  líneas guarda cada línea sin los espacios del final (con mucha salida, un tercio menos de
  memoria) y, minimizada o con el modo Quake escondido, la terminal pasa a modo eficiencia
  (EcoQoS de Windows 11) y devuelve la memoria que no usa.
  `LUCQA_PASSTHROUGH=1` prueba el modo *passthrough* de ConPTY (Windows 11 reciente,
  experimental): conhost deja de redibujar la pantalla por su cuenta.
- **Avisos de órdenes largas:** mientras una orden tarda más de 1,5 s, el botón de la
  barra de tareas muestra progreso (y los programas que envían `OSC 9;4`, como winget,
  su porcentaje). Si una orden tarda más de 10 s (`LUCQA_NOTIFY=segundos`) y la ventana
  no está delante, el botón parpadea al terminar, o se pone en rojo si falló. La parte de
  COM de la barra de tareas solo se carga la primera vez que hace falta.

### Agentes (Claude Code, OpenCode…)

- **Cada pestaña sabe en qué está su agente**, sin configurar nada: los agentes animan un
  símbolo al principio del título mientras trabajan (◐ ◓ ◑ ◒) y lo dejan quieto al parar.
  El puntito del ícono de la pestaña lo dice: **azul** trabajando, **ámbar** te necesita
  (sonó la campanita o mandó una notificación, `OSC 9` u `OSC 777`), **verde** terminó sin
  que lo vieras (se quita al mirar la pestaña). Con un agente abierto ya no sale el amarillo
  de "orden en marcha", que con Claude Code estaba siempre. El botón de la barra de tareas
  sigue a la pestaña activa: ocupado, amarillo si te necesita, nada si terminó.
- **Programas que dicen su estado:** un agente (o un script) que mande `OSC 7501`, el
  *Program Status Protocol* de [herdr](https://herdr.dev/core/), manda sobre lo que se
  deduce del título: `printf '\e]7501;state=blocked:app=mi-agente\e\\'`. Estados
  `working` (azul), `blocked` o `error` (ámbar, te necesita), `done` (verde), `idle` y
  `clear` (vuelve a deducirlo del título); además `kind=permission|question|auth` y
  `msg=<base64>`, que salen en el aviso. Al volver el prompt de lucqa se olvida.
- **Ir al agente que te necesita:** `Ctrl+Shift+A` (`⌘⇧A` en macOS, o `▾` → *Ir al
  agente que te necesita*) va a la siguiente pestaña (o panel) que pide algo; si no hay, a
  la que terminó sin que la vieras. Pulsado otra vez, recorre las demás.
- **Lista de agentes** (`Ctrl+Shift+B`; `⌘⇧B` en macOS): una columna a la izquierda con todos
  los agentes de todas las pestañas y paneles, en cuatro grupos por urgencia: *te
  necesitan*, *terminaron sin que los vieras*, *trabajando* y *parados*. Cada estado tiene
  su color y además su forma y su palabra (rombo con «!», visto, medio círculo, aro), así
  que no depende solo del color. Cada fila dice la pestaña, el agente (`claude`, `codex`…
  o el `app=` de `OSC 7501`) y desde cuándo; un clic lleva a él. Se recuerda si estaba
  abierta (`LUCQA_AGENT_LIST=1`).
- **Paneles:** una pestaña puede tener varias terminales lado a lado o una encima de otra
  (`Alt+Shift++`, `Alt+Shift+-`). Cada panel es su propia shell con su agente: el punto de
  la pestaña muestra el más urgente de ellos, y la lista y `Ctrl+Shift+A` los ven uno a
  uno. La sesión los guarda tal cual: al volver, la pestaña sale dividida igual, con cada
  agente en su conversación.
- **Aviso de Windows** cuando un agente de una pestaña que no estás mirando termina o te
  pide algo; al pulsarlo se va a esa pestaña. Se quita en Opciones → *Avisar cuando un
  agente termina*. Para que Claude Code avise también cuando pide permiso, elige
  *Terminal Bell* en sus notificaciones (`/config`).
- **Ficha de la pestaña:** con el ratón un momento encima sale su título entero, en qué
  está el agente y desde cuándo, su memoria (la de todos sus procesos: el agente, sus
  Node, los servidores MCP…, como el Administrador de tareas), cuántos procesos tiene, su
  CPU y su carpeta. Sale de su Job Object: no cuesta nada mientras no se mira.
- **Procesos que quedaron vivos:** si al salir un agente quedan procesos suyos en la pestaña
  (un servidor MCP, un `npm run dev`…), llega un aviso; el clic derecho en la pestaña los
  lista (*Procesos*) y *Terminar los que quedaron vivos* los cierra.
- **Sesión:** al cerrar la ventana se guardan sus pestañas en `%USERPROFILE%\.lucqa_sesion`
  (`~/.lucqa_sesion` en macOS: carpeta, nombre y agente) y al abrir lucqa-term vuelven.
  Además, cada 10 s se mira si algo cambió (una pestaña nueva, otra carpeta, un agente que
  empieza o termina) y, si cambió, se guarda ya, con la conversación de cada Claude Code:
  si se va la luz o el sistema se cuelga, al volver se recupera la última. Se escribe en un
  archivo aparte y luego se renombra, así que un corte a mitad nunca deja una sesión rota. Cada Claude Code se retoma en
  **su** conversación (`claude --resume <id>`, buscada por el título que tenía) y OpenCode
  con `opencode -c`. Opciones → *Al abrir, restaurar*: pestañas y agentes, solo pestañas o
  nada. Si se cierran todas las pestañas una a una no queda nada que recuperar. No se usa
  en el modo Quake ni si se abre con una orden (`lucqa-term pwsh`).

### Modo Quake: `lucqa-term --quake`

Una terminal que baja desde arriba de la pantalla con **Win+º** (en macOS, **Ctrl+º**; la
tecla de debajo de `Esc`, en cualquier distribución de teclado) y se esconde con el mismo
atajo. Escondida no consume CPU. En Windows, volver a ejecutar `lucqa-term --quake` también
la muestra o la esconde.

- `LUCQA_QUAKE_KEY`: otro atajo, p. ej. `ctrl+alt+t`, `win+f12`, `ctrl+space`.
- `LUCQA_QUAKE_HEIGHT`: alto en % de la pantalla (45 por defecto).
- Para tenerla siempre a mano: un acceso directo a `lucqa-term.exe --quake` en
  `shell:startup` (Win+R → `shell:startup`).

Además: colores de 16, 256 y 24 bits, caracteres de doble ancho (CJK), negrita, subrayado,
pantalla alternativa, título de ventana dinámico, barra de título oscura y nitidez en
pantallas HiDPI. La ventana se cierra cuando termina la shell.

## La shell (`lucqa`)

```text
lucqa                 sesión interactiva
lucqa script.lq       ejecuta un archivo de comandos
lucqa -c "ls | sort"  ejecuta un comando y sale
lucqa --norc          sin cargar %USERPROFILE%\.lucqarc
```

Dentro: `help` lista todo. Resumen:

- **Editor de línea propio**, como fish:
  - **Resaltado** mientras escribes: la orden en verde si existe (interno, alias,
    programa del `PATH`) y en **rojo si no**; cadenas en amarillo, variables en cian,
    operadores en magenta, opciones en gris y las rutas que existen, subrayadas.
  - **Sugerencias en gris** con la orden más reciente del historial que empieza igual:
    `→` o `Fin` la aceptan entera, `Ctrl+→` una palabra.
  - **`Ctrl+R`** busca en el historial por cualquier parte del texto (otra vez `Ctrl+R`:
    la anterior; `Enter` la ejecuta, `→` la deja para editar, `Esc` cancela).
  - `↑`/`↓` recorren el historial **filtrando por lo ya escrito**.
  - `Ctrl+←/→` por palabras, `Ctrl+Retroceso`/`Ctrl+W` borran palabra, `Ctrl+Supr`,
    `Ctrl+U`/`Ctrl+K` (hasta el inicio/fin), `Inicio`/`Fin`, `Esc` borra la línea.
  - **Seleccionar como en el Bloc de notas:** `Mayús` + `←/→` (con `Ctrl`, por palabras),
    `Mayús+Inicio/Fin`, `Ctrl+A` todo. Con algo seleccionado, `Retroceso`/`Supr` lo
    borran, escribir lo reemplaza, `Ctrl+X` corta, `Ctrl+C` copia (sin selección, `Ctrl+C`
    sigue cancelando), `Esc` quita la selección y `Ctrl+Z` deshace.
  - **Con el ratón (en lucqa-term):** arrastrar sobre la orden que escribes (o doble clic en
    una palabra) la selecciona en el editor, y un clic coloca el cursor ahí.
  - Solo lee el sistema de archivos para saber si algo existe: no lanza nada.
  - **Texto pegado con varias líneas no se ejecuta solo:** se muestra con un aviso y espera
    `Enter` (`Esc` lo descarta). Una línea pegada con su salto final se queda escrita para
    revisarla. Protege de órdenes escondidas en lo que se copia de una web.
- **Tab** completa comandos (internos, alias y programas del `PATH`) y rutas.
  Añade comillas si hace falta y, tras `cd`, solo propone carpetas. Si hay
  varias opciones, completa la parte común; si no puede avanzar, las lista.
- **Historial persistente con contexto** en `%USERPROFILE%\.lucqa_history`, compartido
  entre sesiones: cada orden guarda la carpeta y cómo terminó. La sugerencia gris prefiere
  lo que **funcionó en esta carpeta**, y nunca propone órdenes que no existían.
  Una orden que empieza por espacio no se guarda, ni las que **parecen llevar una clave**
  (`password`, `token`, `secret`, `Authorization:`, claves `sk-…`, `ghp_…`, `AKIA…`; más
  palabras en `LUCQA_HISTIGNORE=a,b`). `history -c` lo borra.
- **¿Quisiste decir…?** Si escribes `gti status`, propone `git status` (comparando con los
  internos, alias y programas del `PATH`) y la deja como sugerencia gris: `→` y `Enter`.
  También corrige la suborden de `git`, `cargo` y `npm`: `git stauts` → `git status`.
- **Tab entiende herramientas** leyendo sus archivos, sin lanzarlas: subórdenes de `git`,
  `cargo` y `npm`; ramas de git en `git checkout`/`switch`/`merge`…; scripts de
  `package.json` en `npm run`/`pnpm`/`yarn`/`bun`; objetivos de `Makefile` y recetas de `justfile`.
- **Órdenes peligrosas:** `rm -rf /`, `rm -rf ~`, `rd /s /q C:\`, `del /s C:\*`, `format D:`,
  `diskpart`… piden escribir «si» antes de ejecutarse.
- **UTF-8:** la consola pasa a la página 65001 (se restaura al salir), así las tildes de
  los programas externos llegan bien por tuberías: `dir | grep año`.
- **`z` salta a tus carpetas frecuentes**, como zoxide: `z lucqa` va a
  `C:\cli-lucqa`, `z proy src` a `…\proyectos\web\src` (las palabras en orden, la
  última en el nombre de la carpeta). Gana la más usada y reciente. `z -l` lista,
  `z -` vuelve. Se guarda en `%USERPROFILE%\.lucqa_dirs` (texto, pocos KB).
- **Más teclas:** `Ctrl+L` limpia la pantalla y conserva el historial de desplazamiento,
  igual que PowerShell (lo que estabas escribiendo se mantiene). `Ctrl+D` con la línea
  vacía cierra la shell. `cls`/`clear` lo borran todo, historial incluido.
- **Operadores:** `|`, `>`, `>>`, `<`, `2>`, `2>&1`, `&&`, `||`, `;`, `&`.
- **Expansión:** `$VAR`, `${VAR}`, `%VAR%`, `$?`, `~`, comodines `* ?`.
  `"dobles"` expanden, `'simples'` no, `` ` `` escapa (la `\` queda libre para rutas).
  Variables dinámicas como en cmd: `%ERRORLEVEL%`, `%CD%`, `%DATE%`, `%TIME%`,
  `%RANDOM%`, y además `$HOME`, `$USER`, `$HOSTNAME`, `$PWD`.
- **Programas:** se buscan en el `PATH` con `PATHEXT` (`npm` encuentra `npm.cmd`).
  Por seguridad no se busca en la carpeta actual: usa `.\programa`.
  Las apps de ventana no bloquean la shell.
- **Colores:** se desactivan si existe la variable `NO_COLOR`.

### Scripts: `for`, `while`, `if`, `$(…)`

Con la sintaxis de bash, en una línea o en varias (la shell pide las que faltan con `…`,
y en los scripts `.lq` y el `.lucqarc` un bloque puede ocupar varias líneas):

```sh
for f in *.log; do echo $f; done
while test $N -lt 3; do set /a N+=1; done        # y until
if test -f Cargo.toml; then cargo build; elif test -f package.json; then npm i; else echo nada; fi
echo hoy es $(date +%Y-%m-%d) y 2*(3+4) = $((2*(3+4)))
```

- `break`, `continue`; `test` / `[ … ]` con `-e -f -d -s -z -n`, `= !=`,
  `-eq -ne -lt -le -gt -ge` y `!`.
- `!!` repite la orden anterior y `!$` es su último argumento (se muestra cómo quedó);
  `Alt+.` inserta ese último argumento al escribir (repetido, los de órdenes anteriores).
- Escribir solo una carpeta entra en ella: `..`, `...` (dos arriba), `src`, `~\proyectos`,
  `"mi carpeta"`. Se pinta en azul y **Tab la completa** también en la primera palabra
  (`we` + Tab → `web\`). Si una carpeta de aquí coincide, Tab solo la compara con los
  internos y alias, no con los programas del sistema.
- `Ctrl+Z` deshace en el editor (lo escrito seguido cuenta como un cambio).
- Los `for %i in (…) do` e `if exist …` de cmd siguen yendo a cmd.

### IA bajo demanda: `?` y `??`

Nada cargado en reposo: WinHTTP (que trae Windows) se carga solo al usarla.

```text
? comprime la carpeta src sin node_modules     propone una orden
??            (o Alt+E)                         explica por qué falló la última orden
? --clave                                       guarda la clave de la API de Claude
? --olvidar                                     la borra
```

- La orden propuesta **queda escrita en el prompt, resaltada, para revisarla**: nunca se
  ejecuta sola. `??` explica la causa en pocas frases y deja el arreglo igual.
- **Qué se envía:** solo la petición (o la orden que falló y hasta 40 líneas de su salida,
  leídas de la pantalla), y se avisa antes de enviarla. Se quitan la carpeta de usuario
  (`~`), los nombres de usuario y equipo y lo que parezca una clave.
- **La clave** se guarda en el Administrador de credenciales de Windows, no en un archivo.
  También sirve `ANTHROPIC_API_KEY`.
- Modelo: `claude-opus-5-5` (esfuerzo bajo, porque solo genera una orden); otro con
  `LUCQA_AI_MODEL`. **Local:** `LUCQA_AI=ollama` usa Ollama en `127.0.0.1:11434`
  (`LUCQA_AI_URL` para otra dirección).
- `Ctrl+C` cancela la espera.

### Comandos tipo Linux (internos, sin dependencias)

| Archivos | Texto | Entorno y procesos |
|---|---|---|
| `ls [-alAtSr1]` | `grep [-ivnclrwFEhHsq] [-e P]` | `set`, `export`, `unset`, `env`, `printenv` |
| `cd [-\|~\|dir]`, `pwd` | `head [-n N\|-N] [-c N]` | `alias`, `unalias`, `which`, `history [-c]` |
| `pushd`, `popd`, `dirs` | `tail [-n N] [-f]` | `ps [filtro]`, `kill [-9] PID\|nombre` |
| `cat [-n]`, `touch` | `wc [-lwcm]` | `sleep N`, `time CMD`, `date [+%Y-%m-%d…]` |
| `cp [-r]`, `mv`, `rm [-rf]` | `sort [-rnufb]`, `uniq [-cdiu]` | `source`/`.`, `title`, `path` |
| `mkdir`, `rmdir` | `tee [-a]`, `echo [-n]` | `true`, `false`, `exit [n]` |
| `find [ruta] [-name\|-iname P] [-type f\|d] [-maxdepth N]` | `basename`, `dirname` | `help` |
| `z palabras`, `z -l`, `z -` | | `open [archivo\|carpeta\|url]` |
| `tree [-a] [-d] [-L N] [ruta]` | | |
| `du [-s] [ruta…]` | | |

- **`ls` y `tree` con íconos** en lucqa-term: el logo de svgl que toca a cada archivo
  (`.rs` Rust, `.py` Python, `Dockerfile` Docker, `package.json` npm, `.html`, `.css`,
  `.md`, `.json`…) y propios para carpetas, imágenes, comprimidos, configuración,
  bloqueos, audio/vídeo y texto. Con `LUCQA_ICONS=nerd`, glifos de Nerd Font.
  Colores por tipo: carpetas azules, ejecutables verdes, imágenes magenta,
  comprimidos rojos.
- **`du`** muestra qué ocupa cada cosa de la carpeta, de mayor a menor, con una barra.
  `du -s` solo el total. `Ctrl+C` lo para.
- **`tree`** dibuja el árbol (sin ocultos salvo con `-a`; no sigue enlaces). Con
  opciones `/x` se usa el `tree` de Windows.
- **`open`** abre con el programa asociado; sin argumentos, la carpeta en el Explorador.

`grep` usa expresiones regulares extendidas (`. [] * + ? {n,m} | () ^ $ \d \w \s \b`)
y, si el patrón no tiene caracteres especiales, una búsqueda literal más rápida.
En modo recursivo se salta las carpetas ocultas (`.git`, `.cargo`…) y los archivos binarios.
`tail -f` sigue el archivo hasta `Ctrl+C`.

### SSH con varios servidores

lucqa no trae un cliente SSH propio: usa el `ssh` de Windows (Cliente OpenSSH) y le pone
facilidades alrededor, leyendo `~/.ssh/config` (con sus `Include`) y `~/.ssh/known_hosts`
sin lanzar nada.

- **Tab completa los servidores** en `ssh`, `scp`, `sftp`, `rsync`, `mosh` y `ssh-copy-id`:
  `ssh pr` + Tab → `prod-`, y otra vez Tab lista `prod-cache prod-db prod-web`. Respeta
  `usuario@` (`ssh root@prod-w` → `root@prod-web`), en `scp`/`rsync` termina en `:` para
  seguir con la ruta remota, y tras `-J` propone el servidor de salto. Tras `-i` o `-p`
  no se mete: ahí van rutas o números.
- **`ssh-copy-id [-i clave] [-p puerto] [usuario@]servidor`**, que Windows no trae: añade tu
  clave pública (`id_ed25519`, `id_ecdsa` o `id_rsa`) al `authorized_keys` del servidor sin
  repetirla. La próxima vez entras sin contraseña.
- **Cada pestaña dice a qué servidor está conectada:** mientras dura `ssh prod-web`, el
  título es `ssh prod-web` (si el servidor pone su propio título, se ve el suyo).
- **Reconectar:** si ssh termina con error de conexión (código 255: se cortó o no se pudo
  conectar), la orden queda escrita: `Enter` reintenta y `Esc` la descarta.
- **Pestaña SSH** en lucqa-term: menú `▾` → *Nueva pestaña SSH* lista los servidores de
  `~/.ssh/config` y abre cada uno en una pestaña nueva. La shell local sigue debajo: al
  salir del servidor se vuelve a ella. *Editar ~/.ssh/config* lo abre en el Bloc de notas.

Un `~/.ssh/config` mínimo para tener los servidores a mano:

```text
Host prod-web
    HostName 203.0.113.10
    User deploy
Host prod-db
    HostName 203.0.113.11
    ProxyJump prod-web
```

### Compatibilidad con cmd

- `dir`, `for`, `if`, `start`, `ver`, `vol`, `mklink`, `assoc`, `ftype`, `color`, `call`,
  `goto`… los ejecuta `cmd.exe` con la orden tal cual se escribió (sin expandir comodines).
- Los internos que comparten nombre con cmd (`copy`, `del`, `move`, `ren`, `rd`, `sort`,
  `where`, `date`) se resuelven en la shell. Pero si llevan opciones `/x` los atiende
  Windows: `rd /s /q`, `copy /y`, `del /q`, `sort /r`, `date /t`, `time /t`.
- `find` funciona en los dos estilos: `find . -name "*.rs"` es el de Linux, y
  `find "texto" archivo` o `find /c "x"` es el de Windows.
- `set /a X=2*(3+4)` (aritmética de cmd, con `+= -= *=`…) y `set /p NOMBRE=Pregunta:`.
- `echo.`, `echo off`, `@orden`, `rem`, `::`, `exit /b N`, `pushd`/`popd`, `title`, `path`.
- Límites: un `.bat` se ejecuta en su propio `cmd` y no puede cambiar las variables de la
  shell. Para `if errorlevel` o bloques complejos, usa `cmd /c "..."`.

### Tema "estelar" (por defecto)

Al estilo de [Starship](https://starship.rs): texto con color sin fondos, los módulos
unidos por `on`, `is`, `via` y `took`, una línea en blanco entre orden y orden, y el
carácter `❯` debajo, verde si todo fue bien y rojo si falló. En lugar de los emoji de
Starship lleva los logos de svgl en color.

```text
🐱 demo\src on  main is 📦 v0.3.1 via 🦀 rust via 🐳 docker took 2.3s × 1
❯
```

- **Ruta** (cian): dentro de un repositorio empieza en la carpeta del repo, si no en `~`;
  muestra como mucho las 3 últimas carpetas.
- **Git** (magenta): la rama, con el logo de GitHub, GitLab o git.
- **Paquete** (naranja): la versión del proyecto.
- **Lenguaje**: el logo y el nombre, con el color de cada módulo de Starship. Docker
  aparece aparte si hay un `Dockerfile` o un `compose`.
- **Duración** (amarillo): si la orden pasó de 2 s. **Error** (rojo): el código de salida.

Diferencias con Starship: no muestra la versión del compilador (`rustc`, `node`…) ni
el estado de git (`[!?]`), porque para eso hay que lanzar programas en cada prompt.

### Tema "tundra": `LUCQA_THEME=tundra`

Un prompt de dos líneas al estilo Oh My Posh, con la paleta del buey almizclero: pelaje
pardo, astas marfil, hielo, tundra y aurora boreal.

```text
◖ 🐱 ▶ 🏠 ~  proyectos  web ▶  main ▶ ⚛ tundra-web 1.2.0 🐳 ▶ ⏱ 3.2s ▶ × 1 ◗
❯
```

| Segmento | Qué muestra | Cómo lo sabe (sin lanzar nada) |
|---|---|---|
| gatito | el logo de lucqa | — |
| ruta | casa o carpeta, carpetas separadas por , la última en negrita; las rutas largas se acortan por el medio | carpeta actual |
| git | logo de GitHub, GitLab o git y la rama | `.git/HEAD` y `.git/config` |
| proyecto | logo del lenguaje o framework, nombre y versión, y Docker si hay `Dockerfile`/`compose` | `Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod`, `pubspec.yaml`, `*.csproj`… |
| duración | lo que tardó la última orden, si pasó de 2 s | reloj de la shell |
| error | el código de salida, si no fue 0; además la `❯` se pone roja | `$?` |

Proyectos que reconoce: Rust, Node (con Bun, Next.js, Angular, Svelte, Vue, React, Vite
o TypeScript según el proyecto), Deno, Python, Go, Dart/Flutter, Kotlin, Java, C#/.NET,
PHP, Ruby, Swift, C++ y Docker.

**Logos.** Los logos son los de [svgl.app](https://svgl.app), pasados a PNG de 64 px y
metidos en `lucqa-term.exe`. La terminal los dibuja **en color** con GDI+, que viene con
Windows. Cada logo va en un carácter del área de uso privado (U+E900…) seguido de un
espacio, y se dibuja encima de las dos celdas. Así la terminal y conhost siempre están de
acuerdo en los anchos. Los separadores powerline (U+E0B0–E0B7) también los dibuja la
terminal, a la medida exacta de la celda: no dependen de la fuente y no dejan costuras.

Fuera de `lucqa-term` los temas se adaptan solos:

| Dónde | Separadores (tundra) | Íconos |
|---|---|---|
| `lucqa-term` | dibujados a medida | logos de svgl en color |
| Windows Terminal | los de Cascadia | estelar: emoji como Starship; tundra: ninguno (o Nerd Font con `LUCQA_ICONS=nerd`) |
| consola clásica | bloques de color y `›` | ninguno |

Variables para ajustarlo:

- `LUCQA_THEME=estelar|tundra|clasico` elige el tema; `clasico` es el prompt de una línea.
- `LUCQA_ICONS=color|nerd|emoji|none` fuerza el tipo de íconos.
- `LUCQA_POWERLINE=0|1` fuerza los separadores.
- Con `NO_COLOR` se usa el prompt clásico.

Para regenerar los íconos (por ejemplo, tras añadir logos en `tools/iconos.ps1` o SVG
propios en `assets/icons-src/`), ejecuta `pwsh tools/iconos.ps1` y vuelve a compilar.
El `build.rs` crea la tabla de íconos a partir de `assets/icons/*.png`.

### Ícono

`assets/lucqa.svg` es el logo: un gatito negro con los ojos cerrados (la cabeza es la ventana de la terminal) sobre un azulejo lila-violeta. `tools/iconos.ps1` lo
convierte en `assets/lucqa.ico` (de 16 a 256 px), y `build.rs` lo mete en los dos `.exe`
como recurso de Windows. El archivo `.res` lo escribe el propio `build.rs`, sin `rc.exe`
ni crates. La ventana de `lucqa-term` y el Explorador muestran ese ícono.

### Prompt propio: `LUCQA_PROMPT`

```text
Marcadores: {cwd} {dir} {git} {branch} {code} {user} {host} {time} {nl} {icon:rust}
Colores:    {red} {green} {yellow} {blue} {magenta} {cyan} {gray} {bold} {reset}
Por defecto: {cyan}{cwd}{reset}{git} {code}{magenta}>{reset}
```

`{git}` muestra la rama actual leyendo `.git/HEAD` directamente, sin lanzar `git`,
así que no frena el prompt. `{code}` solo aparece si la última orden falló.

## Arranque: `~/.lucqarc` (`%USERPROFILE%\.lucqarc` en Windows)

```sh
alias ll=ls -l
alias gs=git status
LUCQA_PROMPT='{gray}{time}{reset} {cyan}{dir}{reset}{git} {code}{magenta}λ{reset} '
EDITOR=notepad
```

## Arquitectura

```text
src/main.rs        shell: argumentos y bucle interactivo
src/term.rs        lo común de la terminal (colores, teclas, columnas) y, por sistema:
  term/windows.rs  FFI con la consola de Windows: teclas en crudo, cursor, VT, Ctrl+C
  term/unix.rs     termios, ioctl y secuencias ANSI; teclas `ESC [ …` → las mismas que en Windows
src/editor.rs      editor de línea: resaltado, sugerencias, Ctrl+R, historial, Tab
src/jump.rs        `z`: carpetas por frecencia
src/guard.rs       órdenes peligrosas y "¿quisiste decir…?" (también subórdenes: git stauts)
src/script.rs      for/while/until/if de bash, test/[
src/ai.rs          `?` y `??`: WinHTTP y Credential Manager en Windows; curl y Llavero en macOS; JSON mínimo
src/parse.rs       lexer (comillas, variables diferidas) y parser (pipelines, && || ;)
src/shell.rs       estado, alias, `time`, `source`
src/exec.rs        pipes, redirecciones, PATHEXT, comodines, apps GUI, reparto shell/Windows/cmd
src/builtins.rs    comandos internos
src/unix.rs        grep, head, tail, wc, sort, uniq, find, tee, date…
src/regex.rs       motor de expresiones regulares mínimo (para grep)
src/arith.rs       aritmética de `set /a`
src/procs.rs       ps y kill: API Toolhelp en Windows, `ps` y kill(2) en Unix
src/complete.rs    autocompletado
src/prompt.rs      prompt configurable, rama de git y tipo de remoto
src/theme.rs       temas "estelar" (Starship) y "tundra" (Oh My Posh), detección de proyecto, modos de íconos
src/glyphs.rs      códigos de los íconos y separadores (compartido con la terminal)
build.rs           tabla de íconos y recurso .res con el ícono (sin rc.exe)
assets/            lucqa.svg / lucqa.ico (el gatito), icons/*.png (logos), icons-src/*.svg
tools/iconos.ps1   descarga los logos de svgl.app y rasteriza todo con Edge sin ventana
tools/instalar.sh  macOS: paquete lucqa-term.app, enlaces en ~/.local/bin y --quake (desinstalar.sh lo quita)
src/history.rs     historial persistente con carpeta y resultado, filtro de claves
src/width.rs       ancho de caracteres (compartido con la terminal)

src/bin/lucqa-term/
  main.rs          elige la versión de cada sistema
  app.rs           Windows: ventana Win32, pestañas, modo Quake, búsqueda, pintado GDI con doble búfer
  mac.rs           macOS: ventana AppKit por objc_msgSend, texto CoreText, barra de pestañas, ficha y menús
  mac/sistema.rs   macOS: avisos, insignia del Dock, sesión y modo Quake (atajo global de Carbon)
  session.rs       sesión: pestañas y la orden que retoma cada agente (común)
  links.rs         Ctrl/⌘+clic: reconocer URLs y rutas con línea (común) y abrirlas (por sistema)
  vt.rs            emulador VT: UTF-8, CSI/OSC/SGR, rejilla, historial, pantalla alternativa
  status.rs        estado del agente a partir del título, procesos y memoria (común)
  opts.rs          Opciones y ~/.lucqa_opciones (común)
  pty.rs           pseudoterminal: pty/windows.rs (ConPTY) y pty/unix.rs (forkpty)
  agents.rs        Windows: procesos del Job Object, avisos y sesión
  menu.rs          Windows: los menús `▾` y de pestaña, dibujados
  taskbar.rs       Windows: progreso en la barra de tareas (ITaskbarList3, COM a mano)
  gdip.rs          Windows: GDI+ para logos en color y separadores powerline con antialiasing
  win.rs           Windows: declaraciones Win32
```

Decisiones para mantenerlo ligero:

- **Editor de línea sin crates.** Lee teclas con `ReadConsoleInputW` y dibuja con
  posiciones absolutas de la consola, corrigiendo si la pantalla se desplazó: funciona
  igual en la consola clásica, en Windows Terminal y en lucqa-term. Al pegar texto se
  redibuja una sola vez al final.
- **La shell avisa a la terminal con secuencias estándar** (`OSC 9;9` carpeta,
  `OSC 9;4` progreso, `BEL`), que también entiende Windows Terminal. No hay canal propio.
- **Terminal con GDI, no GPU.** Para dibujar texto en rejilla, GDI con doble búfer es
  de sobra, y evita cargar Direct3D o un motor web.
- **Un hilo lee la salida** y avisa a la ventana como mucho una vez por fotograma
  pendiente. Si hay mucha salida, se pinta solo lo último.
- **Perfil release** con `opt-level="z"`, LTO, `panic="abort"` y CRT estático.
- **Manifiesto propio** (escrito por `build.rs`): montón segmentado de Windows
  (`SegmentHeap`, menos memoria), rutas de más de 260 caracteres y UTF-8 como página ANSI.

## Pruebas de punta a punta

`lucqa-term --test teclas.txt salida.txt` lanza la shell en una pseudoconsola (en macOS,
un pseudoterminal) sin ventana y le envía las líneas del archivo como pulsaciones (`<TAB>`, `<ENTER>`,
`<UP>`, `<RIGHT>`, `<CTRL-R>`, `<CTRL-W>`, `<CTRL-C>`, `<CTRL-L>`, `<CTRL-D>`, `<ALT-E>`, `<ALT-.>`, `<CTRL-Z>`, `<CTRL-A>`, `<CTRL-X>`, `<S-LEFT>`, `<S-RIGHT>`,
`<S-HOME>`, `<CS-LEFT>`,
`<WAIT>`…). Cada tecla especial se envía aparte, como al teclear; una línea que empieza por
`<PASTE>` se envía de golpe, como un pegado (`<P>` es un salto de línea dentro).
Luego vuelca en `salida.txt` el historial de desplazamiento, la pantalla (tras la marca
`=== pantalla ===`), si la shell sigue viva, la carpeta que avisó y los eventos de
progreso y aviso.

## Contribuir

¿Un error o una idea? Abre un [issue](https://github.com/KDONJS/lq-terminal/issues/new/choose):
hay plantillas para cada caso. Si es un error de la terminal, ayuda mucho saber tu versión
de Windows, cómo la abriste (`lucqa-term`, `--quake`, con otra shell) y, si se cerró de
golpe, el evento del Visor de eventos (Registro de aplicaciones, Id 1000, `lucqa-term.exe`).

Los cambios entran a `master` solo con un *pull request*. Al enviar uno, aceptas que tu aporte
se publique bajo la misma licencia del proyecto (GPL-3.0-or-later).

## Licencia

Copyright (C) 2026 Yorlin Quispe

lucqa es software libre bajo la [GNU General Public License v3.0 o posterior](LICENSE)
(GPL-3.0-or-later). En resumen:

- Puedes **usarlo, estudiarlo, modificarlo y redistribuirlo**, también con fines comerciales.
- Si **distribuyes** lucqa o una versión modificada (por ejemplo, compartiendo el `.exe`), tienes
  que publicar su código fuente completo bajo esta misma licencia, mantener el aviso de
  copyright e indicar qué cambiaste.
- No hay garantía de ningún tipo.

El texto completo, que es el que vale legalmente, está en [LICENSE](LICENSE).
