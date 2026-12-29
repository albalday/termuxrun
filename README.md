# termuxrun

Servidor MCP local para ejecutar comandos de shell en Android con Termux. Está pensado
para clientes como Antigravity CLI (`agy`) que reciben `permission denied` al intentar
arrancar Bash directamente. El servidor selecciona el enlazador de Android cuando
corresponde y prepara el entorno de Termux para cada comando.

Se distribuye el código fuente. Cargo lo compila en el propio teléfono, sin Android
Studio ni NDK. Repositorio previsto en [albalday/termuxrun](https://github.com/albalday/termuxrun).

## Instalación en Termux

Ejecuta estos pasos en una sesión normal de Termux, dentro de tu directorio personal.
Usa Rust 1.87 o posterior. La primera compilación descarga dependencias y puede tardar
varios minutos. Si el móvil tiene poca memoria, usa `-j 1` en la orden de Cargo.

### Desde GitHub

Copia y pega este bloque en Termux para instalar `termuxrun`, las utilidades de
`termux-api` (como `termux-notification`), crear/actualizar `~/.bashrc` con
`~/.local/bin` (para `agy`) y `~/.cargo/bin` (para `termuxrun`), y registrar el plugin
de Antigravity CLI:

```bash
pkg update
pkg install -y rust git bash termux-exec termux-api
cargo install --locked --root "$HOME/.cargo" --git https://github.com/albalday/termuxrun.git termuxrun
"$HOME/.cargo/bin/termuxrun" install --bashrc
source "$HOME/.bashrc"
termuxrun --version
termuxrun doctor
```

Para instalar una versión publicada concreta, añade `--tag v0.1.0` antes del último
`termuxrun`. El archivo `Cargo.lock` fija las dependencias de cada revisión.
En Termux de Google Play, `termux-api` usa el soporte integrado en la propia app
(concede el permiso de notificaciones a Termux en los ajustes de Android si usas
`termux-notification`).
[Paquete Rust de Termux](https://github.com/termux/termux-packages/blob/master/packages/rust/build.sh)
y [opciones de cargo install](https://doc.rust-lang.org/cargo/commands/cargo-install.html).

### Desde el archivo de distribución

Guarda el archivo y su suma SHA-256 en el mismo directorio. Ejecuta las órdenes
desde ese directorio. Descomprime en el almacenamiento privado de Termux porque
el almacenamiento compartido de Android puede impedir ejecutar programas.

```bash
pkg install -y rust bash termux-exec termux-api tar gzip coreutils
sha256sum -c termuxrun-0.1.0.tar.gz.sha256 &&
tar -xzf termuxrun-0.1.0.tar.gz -C "$HOME" &&
cd "$HOME/termuxrun-0.1.0" &&
cargo install --locked --root "$HOME/.cargo" --path .
"$HOME/.cargo/bin/termuxrun" install --bashrc
source "$HOME/.bashrc"
termuxrun doctor
```

El archivo incluye el proyecto y sus plantillas. Cargo necesita conexión para
obtener las dependencias que falten en la caché.

## Configuración de Antigravity CLI

Si ya ejecutaste el bloque de instalación anterior, este paso ya está hecho. Para
reinstalar o actualizar solo el plugin sin recompilar:

```bash
termuxrun install --bashrc
```

El instalador escribe `plugin.json`, `mcp_config.json` y `rules/AGENTS.md` en
`~/.gemini/config/plugins/termuxrun/`. Repetirlo actualiza estos tres archivos.
Con `--bashrc` crea `~/.bashrc` si no existe y añade
`export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"` si faltan esas rutas
(cubre tanto `agy` en `~/.local/bin` como `termuxrun` en `~/.cargo/bin`). Omite la
opción si gestionas el `PATH` por tu cuenta. Con otro shell, añade ese `export` a su
fichero de inicio.

Reinicia `agy` fuera de ZeroChat, abre `/mcp` y comprueba que aparecen
`run_command` y `check_command`. Pide ejecutar `pwd && git --version` en un proyecto.
Revisa cada solicitud antes de autorizarla. El servidor ejecuta órdenes con los
permisos de tu usuario y `cwd` solo elige el directorio de trabajo.

Si el instalador detecta un directorio con un manifiesto desconocido, revisa su
contenido y guarda una copia antes de usar `termuxrun install --force`.

## Otros clientes MCP

```bash
termuxrun install --target json
```

Copia la entrada `mcpServers.termuxrun` en la configuración del cliente si admite ese
formato. Para otros formatos usa los valores de `command` y `args` que imprime la
orden. No sobrescribas las demás entradas. Esta opción solo escribe en la terminal.
El cliente inicia `termuxrun mcp` por entrada y salida estándar.

Cuando `AGY_ZEROCHAT_ACP=1` o `TERMUXRUN_DISABLED=1`, el servidor oculta sus dos
herramientas y rechaza las llamadas para evitar duplicidades con ZeroChat.

## Uso y diagnóstico

```bash
termuxrun --help
termuxrun doctor
termuxrun exec --cwd "$HOME" -- 'pwd && git --version'
termuxrun exec -- printf '%s\n' 'argumento con espacios'
```

Con un argumento, `exec` interpreta una línea de shell. Con varios, conserva los
argumentos separados. El código de salida corresponde al comando ejecutado.

- `doctor` muestra el shell, el enlazador, la biblioteca de Termux y el plugin.
  Deberías ver `ok` y `script-ok` y obtener código de salida 0. Puede ejecutarse
  antes de instalar el plugin.
- Si falta `libtermux-exec.so`, comprueba `pkg show termux-exec` y reinicia Termux
  tras instalar el paquete.
- Si Bash no encuentra el programa, usa `"$HOME/.cargo/bin/termuxrun" install --bashrc`
  y abre una sesión nueva.
- Si mueves el binario, vuelve a ejecutar `termuxrun install` para regenerar las rutas.

### Herramientas MCP

| Herramienta | Uso |
| --- | --- |
| `run_command` | Envía `command` y la ruta absoluta `cwd`. Admite `env`, `timeout_seconds` (1–240, por defecto 30) y `background`. |
| `check_command` | Sin `job_id` lista los trabajos. Con identificador admite `wait_seconds` (0–240), `pattern`, `full_output` y `stop`. |

Si se agota el plazo, el proceso continúa y devuelve un `job_id`. Consulta ese
identificador en la misma sesión. Por defecto recibes solo la salida nueva.
`pattern` acepta alternativas literales como `LISTO|READY` sin distinguir mayúsculas.
`stop: true` solicita la terminación de todo el grupo de procesos. El cierre de
la entrada del servidor también detiene los trabajos activos.

Se permiten ocho trabajos simultáneos. Cada salida conserva hasta 2 MiB iniciales
y 1 MiB finales. Las respuestas largas se recortan a un máximo de 16 000 caracteres.
Consulta [architecture.md](architecture.md) para ver el protocolo y el plan de pruebas.

## Actualización y desinstalación

Para actualizar desde GitHub, repite la orden de `cargo install` y ejecuta
`termuxrun install` si usas el plugin. Reinicia el cliente.

Para quitar el plugin y el binario, cierra el cliente y ejecuta estas órdenes.

```bash
"$HOME/.cargo/bin/termuxrun" uninstall
cargo uninstall --root "$HOME/.cargo" termuxrun
```

Se conserva `~/.bashrc`. Retira manualmente las entradas añadidas a otros clientes.

## Desarrollo y distribución

Con Rust y Cargo instalados, ejecuta desde la raíz del proyecto en Linux o Termux.

```bash
cargo test --locked
cargo build --release --locked
./target/release/termuxrun doctor
```

Para preparar una entrega desde Linux usa GNU Make, GNU tar, gzip y coreutils.

```bash
make dist
cd target/dist
sha256sum -c termuxrun-0.1.0.tar.gz.sha256
```

Comprueba el funcionamiento en un dispositivo real siguiendo la sección 8 de
[architecture.md](architecture.md). Publica el código y `Cargo.lock` en
`albalday/termuxrun`, etiqueta la revisión con la versión de Cargo precedida por
`v` y adjunta el archivo `.tar.gz` y su `.sha256` a la versión de GitHub.
El paquete generado por `make dist` incluye la licencia del proyecto
y excluye los binarios.

La compilación cruzada sigue disponible como opción para desarrolladores con
[Android NDK](https://developer.android.com/ndk/downloads),
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk) y el destino Rust
`aarch64-linux-android`. `make android` compila para API 24 y verifica el ELF con
`readelf`. La instalación desde el fuente en Termux es independiente de esta tarea.

## Licencia

termuxrun se distribuye bajo la [licencia Apache 2.0](LICENSE).
Se proporciona sin garantías. Las secciones 7 y 8 detallan la exclusión de
garantías y los límites de responsabilidad conforme a la legislación aplicable.
