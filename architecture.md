# Arquitectura y especificación técnica de `termuxrun`

Este documento especifica el diseño completo de **`termuxrun`**, un binario autónomo en **Rust** que actúa como servidor **MCP (Model Context Protocol) por `stdio`** para proporcionar ejecución fiable de comandos de consola (`bash`/`sh`) y gestión de procesos en segundo plano dentro de **Termux en Android (especialmente la edición estándar de Google Play)**, con integración de primera clase como plugin global de **Antigravity CLI (`agy`)** y compatibilidad estándar con cualquier otro cliente MCP.

Está redactado como especificación ejecutable para el agente o desarrollador que implemente el repositorio.

---

## 1. Problema raíz que resuelve

En **Termux de Google Play** (`targetSdkVersion ≥ 29`, requerido por las políticas actuales de Google Play, a diferencia de las compilaciones antiguas con `targetSdkVersion = 28`):

1. **Bloqueo SELinux W^X en datos de aplicación:** el kernel de Android deniega con `EACCES` (`permission denied`) cualquier llamada directa a la syscall `execve()` sobre ficheros ubicados dentro de `/data/data/com.termux/...` (etiqueta SELinux `app_data_file`), aunque tengan permisos `+x` o sean scripts con shebang `#!`.
2. **Cómo lo esquiva Termux normalmente:** los procesos nativos de Termux enlazan contra la `libc` Bionic de Android y llevan `LD_PRELOAD=/data/data/com.termux/files/usr/lib/libtermux-exec.so`. Esta librería intercepta `execve()` **en espacio de usuario (`libc`)**, traduce rutas clásicas (`/bin/sh`, `/usr/bin/env`) a `$PREFIX/bin/...` e invoca en su lugar al enlazador dinámico del sistema:
   ```text
   /system/bin/linker64 /data/data/com.termux/files/usr/bin/<binario> <args...>
   ```
   Como `/system/bin/linker64` reside en la partición `/system` (autorizada por SELinux para `execve`), el kernel permite su ejecución y `linker64` mapea el ELF de Termux con `mmap(PROT_EXEC)`.
3. **Por qué fallan `agy` y otros agentes CLI (en especial los escritos en Go o ejecutados bajo wrappers `glibc`):**
   - **Syscall directa en Go:** el runtime de Go (`syscall.forkAndExecInChild`) invoca la syscall `SYS_execve` directamente en ensamblador sin pasar por `libc`, saltándose `LD_PRELOAD` (`libtermux-exec.so`). Al intentar lanzar `$PREFIX/bin/bash`, recibe inmediatamente:
     ```text
     fork/exec /data/data/com.termux/files/usr/bin/bash: permission denied
     ```
   - **Contaminación o borrado de entorno por wrappers `glibc`:** algunos instaladores/builds de CLIs para Termux ejecutan el agente bajo un entorno `glibc` haciendo `unset LD_PRELOAD` y fijando `LD_LIBRARY_PATH=$PREFIX/glibc/lib`. Incluso si un proceso hijo llegara a arrancar, los binarios Bionic de Termux (`bash`, `git`, `python3`, `node`) fallarían sin su `LD_LIBRARY_PATH` (`$PREFIX/lib`) ni su `LD_PRELOAD` (`libtermux-exec.so`).
   - **Los wrappers con script `#!` no sirven:** colocar un script shim `bash` en el `PATH` falla con el mismo `EACCES`, porque el kernel comprueba SELinux sobre el fichero del script en `/data/data/com.termux/...` antes de leer el shebang.
   - **Ausencia de `~/.local/bin` en `PATH`:** Termux no incluye `~/.bashrc` ni añade `~/.local/bin` (donde se instalan `agy`, `claude`, `uv`, etc.) al `PATH` por defecto.

### Solución que aporta `termuxrun`

`termuxrun` es un binario ligero en Rust compilado contra Android Bionic (ELF PIE dinámico) que:
1. Puede ser arrancado directamente por `agy` o cualquier otro CLI en Go invocando `/system/bin/linker64 <ruta>/termuxrun mcp` (permitido siempre por SELinux).
2. Reconstruye y sanea por sí mismo el entorno Bionic de Termux (`PREFIX`, `LD_PRELOAD` con `libtermux-exec.so`, `LD_LIBRARY_PATH` sin residuos de `glibc`, `PATH` incluyendo `~/.local/bin` y `$PREFIX/bin`, `TMPDIR`, `HOME`), **sin depender de que el cliente MCP le pase variables de entorno**.
3. Lanza el shell (`bash` o `sh`) invocando también él mismo `/system/bin/linker64 <elf_real_de_bash> -c <comando>` con `LD_PRELOAD` ya restaurado en el `envp` del nuevo proceso: `linker64` carga `bash` e inicializa `libtermux-exec.so` dentro de `bash`, de modo que `bash` y **todo su árbol de descendientes** (`git`, `cargo`, `npm`, `python`, scripts con `#!/usr/bin/env ...`) se ejecutan sin restricciones.
4. Incluye un instalador de un solo paso (`termuxrun install`) que registra un **plugin global de Antigravity** en `~/.gemini/config/plugins/termuxrun/` con el servidor MCP y una regla `rules/AGENTS.md` para que `agy` funcione de forma transparente en cualquier carpeta.

---

## 2. Principios de diseño y restricciones críticas de Rust en Android

> **IMPORTANTE — Restricción de binario ELF para `/system/bin/linker64`:**
> En Android/Termux, `termuxrun` **NUNCA** debe distribuirse compilado contra `aarch64-unknown-linux-musl` (estático) ni `aarch64-unknown-linux-gnu` (`glibc`). `/system/bin/linker64` de Android rechaza ejecutables estáticos, ejecutables `ET_EXEC` no-PIE y binarios enlazados contra otra `libc`.

1. **Targets de compilación:**
   - **Producción en Android/Termux:** `aarch64-linux-android` (primario; `armv7-linux-androideabi` y `x86_64-linux-android` opcionales). Produce un ELF `ET_DYN` (PIE) cuyo intérprete es `/system/bin/linker64` y cuyas únicas dependencias dinámicas son las librerías del sistema Android (`libc.so`, `libdl.so`, `libm.so`). Funciona tanto compilado nativamente dentro de Termux (`pkg install rust && cargo install --path .`) como cross-compilado en CI con Android NDK (`cargo-ndk`, API level 24+).
   - **Desarrollo y CI en escritorio:** `x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu` (y macOS si aplica). Cuando no está en Android/Termux (no existe `/system/bin/linker64` o el shell no vive bajo `/data/`), `termuxrun` ejecuta el shell directamente sin `linker64`, permitiendo ejecutar toda la suite de pruebas en Linux estándar.
2. **Dependencias mínimas y sin runtime asíncrono pesado:**
   - Usar hilos estándar (`std::thread`, `std::sync::{Mutex, Condvar, Arc}`) en lugar de `tokio`: un servidor MCP `stdio` local maneja pocas llamadas concurrentes, evita problemas de portabilidad en Android Bionic, compila rápido dentro de un móvil y deja el binario en ~1–2 MB (`strip = true`, `lto = true`, `codegen-units = 1`, `panic = "abort"` en `[profile.release]`).
   - Crates recomendados:
     - `serde` + `serde_json`: serialización JSON-RPC 2.0 y ficheros de configuración.
     - `libc` (o `rustix`/`nix` mínimo): `setsid`, `killpg`, señales (`SIGTERM`, `SIGKILL`) y lectura de cabecera ELF (`\x7fELF`).
     - `clap` (opcional, o parser manual ligero de argumentos dado que la CLI tiene 4 subcomandos sencillos).
     - **Sin expresiones regulares con backtracking:** para el filtrado `pattern` en `check_command`, usar coincidencia literal por alternativas separadas por `|` (case-insensitive o exacta documentada) o el crate `regex` (DFA de tiempo lineal garantizado), nunca motores con backtracking.

---

## 3. Interfaz de línea de órdenes (CLI)

El ejecutable único `termuxrun` ofrece los siguientes subcomandos:

```text
termuxrun mcp
termuxrun install [--target agy|json] [--bashrc] [--force]
termuxrun uninstall [--target agy]
termuxrun doctor
termuxrun exec [--cwd <DIR>] -- <COMMAND>...
termuxrun --version | --help
```

### Comportamiento de cada subcomando

1. **`termuxrun mcp`**
   - Inicia el servidor MCP sobre `stdin`/`stdout` (JSON-RPC 2.0 delimitado por saltos de línea `\n`, codificación UTF-8).
   - **Regla de oro de `stdio`:** jamás escribir trazas, avisos ni texto libre en `stdout`; cualquier log de diagnóstico va exclusivamente a `stderr`.
   - El servidor termina limpiamente cuando `stdin` se cierra (EOF) y mata todos los grupos de procesos de trabajos que sigan en marcha antes de salir.

2. **`termuxrun install [--target agy|json] [--bashrc] [--force]`**
   - `--target agy` (valor por defecto): crea o actualiza de forma atómica el plugin global de Antigravity en `~/.gemini/config/plugins/termuxrun/` (ver sección 6).
   - `--target json`: no toca disco; imprime por `stdout` el objeto JSON de configuración `mcpServers.termuxrun` listo para copiar en cualquier otro cliente MCP (Claude Code, Codex, etc.).
   - `--bashrc`: comprueba de forma idempotente `~/.bashrc` (creándolo si no existe, ya que `$PREFIX/etc/profile` en Termux lo carga automáticamente si existe) y añade `export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"` solo si esas rutas aún no están cubiertas. Sin `--bashrc`, si detecta que el propio binario `termuxrun` o `~/.local/bin` no están en `PATH`, muestra una sugerencia de una línea indicando que puede pasarse `--bashrc`.
   - Resuelve la ruta absoluta real del propio binario (`std::env::current_exe()` — **ojo en Termux Google Play**: cuando un binario se ejecuta vía `linker64`, `/proc/self/exe` puede devolver `/system/bin/linker64` o `/apex/com.android.runtime/bin/linker64`! Ver sección 4.1 para la resolución segura de la ruta de `termuxrun`).

3. **`termuxrun uninstall [--target agy]`**
   - Elimina el directorio `~/.gemini/config/plugins/termuxrun/` si existe (no modifica `~/.bashrc` ni `config.json` del usuario).

4. **`termuxrun doctor`**
   - Imprime un informe claro de diagnóstico y devuelve código de salida `0` si todo está operativo o `1` si hay un fallo bloqueante:
     - Entorno detectado (`Termux` sí/no, `PREFIX`, arquitectura 64/32 bits).
     - Enlazador del sistema (`/system/bin/linker64` o `/system/bin/linker`).
     - Librería `libtermux-exec.so` en `$PREFIX/lib/libtermux-exec.so`.
     - Shell resuelto (`$PREFIX/bin/bash` o `$PREFIX/bin/sh`) y verificación de cabecera `\x7fELF`.
     - **Prueba real de humo:** ejecuta un subcomando real mediante el motor interno (`echo ok` y ejecución de un script temporal con shebang `#!/usr/bin/env sh` en `TMPDIR`) simulando un entorno padre sin `LD_PRELOAD` para certificar que `linker64` + restauración de `libtermux-exec.so` funcionan en ese dispositivo.
     - Estado de instalación del plugin en `~/.gemini/config/plugins/termuxrun/` y estado de `~/.local/bin` en `PATH`.

5. **`termuxrun exec [--cwd <DIR>] -- <COMMAND>...`**
   - Ejecuta un comando puntual usando el motor de saneamiento Bionic y `linker64`, reenviando código de salida y `stdout`/`stderr`. Útil para depuración manual y como wrapper CLI fuera de MCP.

---

## 4. Motor de ejecución y saneamiento Bionic en Termux

### 4.1. Trampa conocida en Termux Google Play: `/proc/self/exe` (`current_exe()`)

En Termux de Google Play, cuando un proceso fue lanzado mediante `/system/bin/linker64 /ruta/a/termuxrun`, `std::env::current_exe()` (que lee `/proc/self/exe`) **devuelve la ruta a `linker64`** (`/system/bin/linker64` o `/apex/.../linker64`), no la ruta a `termuxrun`.

Para obtener la ruta real del binario `termuxrun` en `termuxrun install`:
1. Comprobar `std::env::current_exe()`. Si su nombre base **no** empieza por `linker` (`linker`, `linker64`), usar esa ruta.
2. Si apunta a `linker*`, inspeccionar `std::env::args_os().next()` (`argv[0]`):
   - Si contiene `/` y existe como fichero ELF, `canonicalize` (o conservar la ruta absoluta en `$PREFIX/bin/termuxrun` / `~/.cargo/bin/termuxrun` / `~/.local/bin/termuxrun`).
   - Si es un nombre simple (`termuxrun`), buscarlo en `PATH`, `$PREFIX/bin`, `~/.cargo/bin` y `~/.local/bin`.

### 4.2. Detección del entorno y del linker de Android

- **`PREFIX` de Termux:** leer `os.environ["PREFIX"]` si apunta a un directorio existente; en su defecto, usar `/data/data/com.termux/files/usr` si existe en disco.
- **Es entorno Termux (`is_termux`):** `TERMUX_VERSION` está definido o `PREFIX` existe bajo `/data/data/com.termux/` (o `/data/user/`).
- **Linker del sistema (`android_system_linker`):**
  - En arquitecturas de 64 bits (`cfg!(target_pointer_width = "64")`): `/system/bin/linker64` (respaldo `/apex/com.android.runtime/bin/linker64`).
  - En 32 bits (`cfg!(target_pointer_width = "32")`): `/system/bin/linker`.
  - Solo se usa `linker64` para lanzar un ejecutable destino si: (a) el fichero linker existe, (b) estamos en Android/Termux (` destino` bajo `/data/`), y (c) el destino resuelto tras seguir symlinks (`std::fs::canonicalize`) es un binario ELF válido (sus primeros 4 bytes son `\x7fELF`, nunca un script de texto `#!`).

### 4.3. Reconstrucción del entorno del proceso hijo (`build_child_env`)

Partiendo de las variables de entorno actuales del proceso `termuxrun`:

1. **Eliminar variables internas de control** que no deben filtrarse o que perturban herramientas hijas si procede, aplicando después las variables extra opcionales solicitadas en `arguments.env` de `run_command`.
2. **Si `is_termux` es verdadero:**
   - `PREFIX`: asegurar `$PREFIX` (`/data/data/com.termux/files/usr`).
   - `HOME`: si falta o no existe, fijar `/data/data/com.termux/files/home`.
   - `TMPDIR`: si falta o apunta a un directorio inexistente/no escribible, fijar `$PREFIX/tmp`.
   - `LD_PRELOAD`: comprobar si existe `$PREFIX/lib/libtermux-exec.so`. Si existe y no figura ya en `LD_PRELOAD`, añadirlo (o fijarlo a `$PREFIX/lib/libtermux-exec.so`). Esto garantiza que `bash` pueda ejecutar scripts con `#!/bin/sh`, `#!/usr/bin/env ...` y cualquier binario de `$PREFIX/bin` o `~/.local/bin`.
   - `LD_LIBRARY_PATH`: filtrar cualquier segmento que contenga `/glibc` (residuo de wrappers `glibc` de `agy`) y asegurar que `$PREFIX/lib` esté presente en primer lugar.
   - `PATH`: conservar los segmentos actuales, pero garantizar siempre la presencia de:
     - `$HOME/.local/bin` (si existe)
     - `$HOME/.cargo/bin` (si existe)
     - `$PREFIX/bin` (siempre en Termux)
3. **Fuera de Termux (Linux/macOS):**
   - Garantizar `~/.local/bin` y `~/.cargo/bin` al final de `PATH` si existen en disco y faltan.
4. **Fijar `PYTHONUNBUFFERED=1`** (salvo que el llamante indique otro valor) para que salidas de scripts en Python lleguen en tiempo real al log en segundo plano.

### 4.4. Resolución y arranque del shell

1. Orden de preferencia del shell:
   - `$PREFIX/bin/bash` (si `is_termux` y existe) → `bash` en `PATH` → `$PREFIX/bin/sh` → `sh` en `PATH` → `/system/bin/sh` (en Android) → `/bin/sh`.
2. Resolver la ruta canónica del binario del shell (`canonical_shell = std::fs::canonicalize(&shell_path)`).
3. Si `should_use_android_linker(&canonical_shell)`:
   - Ejecutar:
     - Programa: `/system/bin/linker64` (o `linker`)
     - Argumentos: `[shell_path_as_str, "-c", command]` *(pasar `shell_path` como primer argumento a `linker64` fija `argv[0]` del shell a su ruta esperada)*.
   - En caso contrario:
     - Programa: `shell_path`
     - Argumentos: `["-c", command]`.
4. **Configuración del subproceso:**
   - `stdin`: `Stdio::null()` (evita que comandos interactivos bloqueen indefinidamente esperando entrada y jamás compite con el `stdin` JSON-RPC del servidor MCP).
   - `stdout` y `stderr`: combinados en un único pipe de salida en orden cronológico (creando un `os_pipe` / duplicando el descriptor `stdout` en `stderr`), igual que una terminal real.
   - `current_dir`: el `cwd` validado de la llamada.
   - `pre_exec` (Unix): llamar a `libc::setsid()` para que cada comando sea líder de su propia sesión y grupo de procesos (`pgid == pid`).

### 4.5. Gestión de trabajos (`JobManager`), segundo plano y truncado

1. **No perder trabajo por timeout:**
   - Cuando `background == false` (por defecto), `run_command` espera hasta `timeout_seconds` (por defecto `30`, rango `1..=240`).
   - Si el proceso termina dentro de ese plazo: devuelve `status: "completed"`, `exit_code`, `duration_ms` y la salida capturada.
   - **Si el plazo vence y el proceso sigue vivo: NO se mata.** El trabajo continúa en segundo plano y `run_command` devuelve `status: "running"`, su `job_id`, el tiempo transcurrido y la salida producida hasta ese momento, indicando al modelo que use `check_command(job_id=...)` para seguir esperando o detenerlo.
   - Cuando `background == true`: espera un margen breve de arranque (`2000 ms`, o menos si termina antes) para capturar errores inmediatos de sintaxis/arranque, y devuelve `status: "running"` (o `"completed"` si ya acabó) con `job_id`.
2. **Prevención de duplicados accidentales:**
   - Si ya hay un trabajo con `status == "running"` con exactamente el mismo `cwd` canónico y el mismo `command.trim()`, `run_command` no lanza otro duplicado: devuelve un error descriptivo indicando el `job_id` en curso para que el agente lo consulte con `check_command` o lo detenga primero con `stop: true`.
3. **Límites de memoria y concurrencia:**
   - `MAX_RUNNING_JOBS = 8`: si ya hay 8 trabajos simultáneos en marcha en esa instancia MCP, rechazar nuevos lanzamientos hasta que termine alguno o se detenga con `check_command(..., stop=true)`.
   - `MAX_FINISHED_JOBS = 32`: al podar trabajos antiguos ya terminados se descartan los más viejos.
   - **Búfer de salida acotado por trabajo:** conservar en memoria/fichero temporal hasta p. ej. `2 MiB` de cabeza + `1 MiB` de cola rodante por trabajo (evita `Out Of Memory` en móviles si un comando imprime gigabytes en bucle).
   - **Truncado por entrega al modelo (`MAX_MODEL_OUTPUT_CHARS = 16_000`):** si el tramo de salida entregado en una respuesta supera `16_000` caracteres (respetando siempre fronteras de carácter UTF-8, nunca cortando un codepoint multibyte), conservar las primeras 60 líneas + aviso `\n\n[... Output truncated: omitted X lines (Y total chars) ...]\n\n` + últimas 40 líneas (con fallback a corte por caracteres mitad/mitad si las líneas son muy largas).
4. **Terminación limpia de árbol (`stop_job` y cierre del servidor):**
   - Enviar `libc::killpg(pid, libc::SIGTERM)` al grupo de procesos (`pid` del líder creado con `setsid`).
   - Esperar hasta `3000 ms` en la `Condvar` de finalización del trabajo.
   - Si sigue vivo, enviar `libc::killpg(pid, libc::SIGKILL)` y recoger el proceso (`wait`) en su hilo vigilante para no dejar procesos zombi.
   - Al cerrarse el bucle de `termuxrun mcp` (EOF en `stdin` porque el cliente MCP terminó la sesión), detener todos los trabajos activos (`SIGKILL` tras breve margen de `500 ms`).

---

## 5. Especificación del protocolo MCP (`termuxrun mcp`)

- **Transporte:** JSON-RPC 2.0 sobre `stdio`, un objeto JSON compacto por línea (`\n`).
- **Concurrencia del servidor:** el hilo principal lee líneas de `stdin`. `initialize`, `notifications/initialized`, `ping` y `tools/list` responden al instante; cada `tools/call` se despacha en un hilo trabajador para que una espera larga en `run_command` o `check_command` no bloquee otras peticiones ni `ping`, protegiendo la escritura en `stdout` con un `Mutex<Stdout>`.
- **Versiones de protocolo MCP:** responder en `initialize` reflejando la `protocolVersion` solicitada por el cliente si es conocida (`"2024-11-05"`, `"2025-03-26"`, `"2025-06-18"`, `"2025-11-25"`) o `"2024-11-05"` por defecto, con `capabilities: {"tools": {}}` y `serverInfo: {"name": "termuxrun", "version": env!("CARGO_PKG_VERSION")}`.
- **Notificaciones JSON-RPC (mensajes sin campo `"id"`):** no devuelven ninguna respuesta por `stdout`.
- **Métodos desconocidos con `"id"`:** devuelven error JSON-RPC `-32601` (`Method not found`).

### 5.1. Modo de convivencia con ZeroChat (`AGY_ZEROCHAT_ACP` / `TERMUXRUN_DISABLED`)

Cuando `agy` se ejecuta **dentro de ZeroChat** (`agy acp`), ZeroChat proporciona su propio servidor MCP `zerochat` y aplica las políticas de permisos por proyecto (`RWX` y `commandPatterns`). Si el usuario tiene instalado el plugin global `termuxrun`, `agy` arrancaría ambos servidores MCP.

Para que convivan automáticamente sin duplicar herramientas ni puentear los permisos de ZeroChat:
- Si en el entorno del proceso `termuxrun` está presente `AGY_ZEROCHAT_ACP=1` o `TERMUXRUN_DISABLED=1`:
  - `tools/list` devuelve `{"tools": []}`.
  - `tools/call` devuelve `isError: true` con mensaje `"termuxrun is disabled inside ZeroChat ACP sessions; use the zerochat MCP server tools instead."`.

### 5.2. Herramientas publicadas (`tools/list`)

#### 1. `run_command`

- **`description`**:
  `"Execute a shell command (bash/sh) in Android/Termux bypassing direct fork/exec restrictions. Always pass the workspace absolute path in 'cwd'. Commands exceeding timeout_seconds continue running in the background and return a job_id for check_command."`
- **`inputSchema`**:
  ```json
  {
    "type": "object",
    "properties": {
      "command": {
        "type": "string",
        "description": "Exact bash/sh command line to execute."
      },
      "cwd": {
        "type": "string",
        "description": "Working directory path (pass the active workspace directory; global MCP servers may not start in your workspace cwd)."
      },
      "timeout_seconds": {
        "type": "number",
        "description": "Seconds to wait before moving the command to the background (1-240, default 30).",
        "default": 30
      },
      "background": {
        "type": "boolean",
        "description": "Set true for daemons or long tasks to background after a short startup check.",
        "default": false
      },
      "env": {
        "type": "object",
        "additionalProperties": { "type": "string" },
        "description": "Optional extra environment variables for this command."
      }
    },
    "required": ["command", "cwd"]
  }
  ```
  *(Nota de validación: `cwd` es `required` en el esquema para forzar a `agy` y otros clientes MCP globales a enviar siempre el directorio del proyecto actual, ya que los plugins globales pueden iniciarse con `cwd` en `$HOME` o en la carpeta del plugin. Si `cwd` empieza por `~/`, expandir al `HOME` real; si no existe o no es un directorio, devolver resultado de herramienta con `isError: true`).*

#### 2. `check_command`

- **`description`**:
  `"Wait on, read new output from, list, or stop background commands started with run_command. Omit job_id to list active and recent jobs."`
- **`inputSchema`**:
  ```json
  {
    "type": "object",
    "properties": {
      "job_id": {
        "type": "integer",
        "description": "Job ID returned by run_command. Omit to list all tracked jobs."
      },
      "wait_seconds": {
        "type": "number",
        "description": "Maximum seconds to wait for completion or pattern match without polling (0-240, default 15).",
        "default": 15
      },
      "pattern": {
        "type": "string",
        "description": "Optional plain-text substring(s) separated by '|' (case-insensitive) that wake check_command early as soon as a matching line appears."
      },
      "stop": {
        "type": "boolean",
        "description": "Set true to terminate the job and its entire process tree (SIGTERM then SIGKILL).",
        "default": false
      },
      "full_output": {
        "type": "boolean",
        "description": "Set true to read from the beginning of the job log instead of only new output since the last check.",
        "default": false
      }
    }
  }
  ```

### 5.3. Formato de respuesta de `tools/call`

Devolver siempre contenido MCP estándar `{"content": [{"type": "text", "text": "<JSON estructurado>"}], "isError": <bool>}` con un objeto JSON claro para el modelo:

```json
{
  "job_id": 1,
  "status": "completed",
  "exit_code": 0,
  "cwd": "/data/data/com.termux/files/home/project",
  "elapsed_ms": 142,
  "truncated": false,
  "output": "..."
}
```
Cuando `status == "running"`, incluir `"returned_because": "timeout_backgrounded" | "background_started" | "wait_elapsed" | "pattern_matched"`.

---

## 6. Integración con Antigravity CLI (`agy`)

Antigravity descubre automáticamente los plugins globales instalados en **`~/.gemini/config/plugins/<nombre>/`**. Empaquetar la integración de `agy` como un **plugin** (en vez de editar `~/.gemini/config/mcp_config.json`) tiene tres ventajas decisivas:
1. Agrupa el servidor MCP **y** la regla de sistema (`rules/AGENTS.md`) que instruye al modelo a usar `termuxrun` desde el primer turno en cualquier carpeta.
2. No pisa ni requiere fusionar un `mcp_config.json` previo del usuario.
3. El usuario puede activarlo o desactivarlo con los comandos nativos de `agy` (`agy plugin enable termuxrun`, `agy plugin disable termuxrun`, `/mcp`), y `agy` conserva esa preferencia en su `config.json`.

> **Por qué NO incluir `hooks.json` en el plugin de `agy`:**
> Aunque Antigravity soporta hooks `PreToolUse` sobre `run_command`, el ejecutor de hooks de `agy` solo admite `"type": "command"` y los lanza mediante `sh -c` con el runtime de Go (`SYS_execve`). En Termux de Google Play ese `sh -c` sufre el mismo `fork/exec … permission denied` (y los hooks de usuario hacen *fail-open* ante error de ejecución), por lo que un `hooks.json` sería inútil y generaría ruido en logs. La redirección se realiza mediante `rules/AGENTS.md`.

### Estructura generada por `termuxrun install`

Directorio destino: `~/.gemini/config/plugins/termuxrun/` (escritura atómica mediante ficheros temporales + `rename` en el mismo directorio):

1. **`plugin.json`**
   ```json
   {
     "name": "termuxrun"
   }
   ```

2. **`mcp_config.json`**
   - Si al instalar estamos en Android/Termux y existe `/system/bin/linker64` (o `/system/bin/linker` en 32 bits) y el binario de `termuxrun` vive bajo `/data/`:
     ```json
     {
       "mcpServers": {
         "termuxrun": {
           "command": "/system/bin/linker64",
           "args": [
             "/data/data/com.termux/files/usr/bin/termuxrun",
             "mcp"
           ]
         }
       }
     }
     ```
   - Si no estamos en Android (p. ej. instalación de prueba en Linux escritorio):
     ```json
     {
       "mcpServers": {
         "termuxrun": {
           "command": "/home/user/.cargo/bin/termuxrun",
           "args": ["mcp"]
         }
       }
     }
     ```
   *(Obsérvese que `mcp_config.json` ni siquiera necesita duplicar variables `env` frágiles como `LD_PRELOAD`, porque `termuxrun` es un ELF Bionic cargado por `linker64` que reconstruye dinámicamente el entorno de Termux en cada ejecución).*

3. **`rules/AGENTS.md`**
   ```markdown
   # Android Termux Shell Execution (`termuxrun`)

   On this Android/Termux host, direct subprocess execution from Go fails due to Android SELinux W^X restrictions (`fork/exec .../bash: permission denied`).

   - When the `termuxrun` MCP server exposes `run_command` and `check_command`, **never** call your built-in `run_command` or `manage_task` tools.
   - Always execute and manage shell commands through the `termuxrun` MCP server (`call_mcp_tool` with `ServerName: "termuxrun"`, `ToolName: "run_command"` or `"check_command"`).
   - Always pass the current workspace's absolute path in the `cwd` argument of `run_command`.
   - (If `zerochat` MCP `run_command` is active instead of `termuxrun`, use `zerochat`'s `run_command` / `check_command`.)
   ```

### Comportamiento de permisos en `agy`

En `agy` interactivo (TUI), toda invocación de `call_mcp_tool` a `termuxrun` pasa por el sistema nativo de revisión de permisos de `agy`, mostrando al usuario el servidor, la herramienta (`run_command`) y los argumentos (`command`, `cwd`) antes de ejecutarla.

---

## 7. Integración con otros CLIs agénticos

El protocolo de `termuxrun mcp` es **100 % MCP estándar**, sin ningún acoplamiento en tiempo de ejecución a `agy`:

- **Cualquier otro CLI compilado en Go en Termux de Google Play** (que sufra el mismo bloqueo `SYS_execve` al arrancar tanto shells como servidores MCP): usa exactamente el JSON emitido por `termuxrun install --target json` (`"command": "/system/bin/linker64", "args": ["<ruta>/termuxrun", "mcp"]`).
- **CLIs en Node.js o Python** (Claude Code, Codex, etc.): normalmente heredan `libtermux-exec.so` por sí mismos, pero si se ejecutan desde un entorno con `LD_PRELOAD` limpio o `PATH` incompleto, también pueden registrar `termuxrun` con la salida de `termuxrun install --target json`.

---

## 8. Estructura del repositorio Rust y plan de pruebas

### Estructura recomendada

```text
termuxrun/
├── Cargo.toml
├── README.md
├── architecture.md
├── src/
│   ├── main.rs          # Entrada CLI y códigos de salida
│   ├── env.rs           # Detección de Termux, current_exe seguro tras linker64, linker del sistema y saneamiento Bionic
│   ├── jobs.rs          # Lanzamiento con setsid, grupos de procesos, Condvar, timeout -> background, truncado UTF-8 y killpg
│   ├── mcp.rs           # Servidor JSON-RPC 2.0 stdio, tools/list, tools/call y guarda AGY_ZEROCHAT_ACP / TERMUXRUN_DISABLED
│   └── install.rs       # Instalador/desinstalador atómico del plugin de agy, salida JSON genérica, --bashrc y doctor
└── tests/
    ├── mcp_protocol.rs  # Pruebas de integración del binario real por stdin/stdout
    └── install_agy.rs   # Pruebas de generación idempotente del plugin, detección de linker y --bashrc en HOME temporal
```

### Pruebas obligatorias antes de dar por cerrada la primera versión

1. **Protocolo MCP real por `stdio` (`tests/mcp_protocol.rs`):**
   - `initialize` → `notifications/initialized` (sin respuesta) → `tools/list` → `tools/call` (`run_command` con `cwd`, código de salida `0` y distinto de `0`, `cwd` inexistente devuelve `isError: true`).
   - Método desconocido devuelve `-32601`.
2. **Transición a segundo plano, espera sin sondeo y terminación de árbol:**
   - Un comando que duerme más que `timeout_seconds` pasa a `status: "running"` con `job_id` sin morir.
   - El mismo comando lanzado de nuevo en el mismo `cwd` mientras corre se rechaza indicando el `job_id` activo.
   - `check_command` con `pattern: "LISTO|READY"` despierta en cuanto el proceso imprime la línea, mucho antes de agotar `wait_seconds`.
   - `check_command(..., stop: true)` sobre un shell que lanzó un proceso nieto (`sh -c 'sleep 60 &'`) mata tanto al shell como al nieto gracias a `setsid` + `killpg`, y lo mismo ocurre al cerrar el `stdin` del proceso `termuxrun mcp`.
3. **Bordes exactos de límites (`N` y `N+1`):**
   - Truncado de salida en `MAX_MODEL_OUTPUT_CHARS` (`N` caracteres pasan íntegros con `truncated: false`; `N + 1` con caracteres UTF-8 multibyte como `ñ`/`🚀` trunca sin pánico ni reemplazo corrupto y marca `truncated: true` con el aviso).
   - Tope `MAX_RUNNING_JOBS` (`8` permitidos, el `9.º` rechazado con `isError: true` hasta liberar uno).
4. **Saneamiento Bionic y convivencia con ZeroChat:**
   - Prueba unitaria de `build_child_env` simulando un entorno Termux contaminado (`LD_PRELOAD` vacío, `LD_LIBRARY_PATH=/data/data/com.termux/files/usr/glibc/lib`, `PATH` sin `~/.local/bin`): verifica que restaura `libtermux-exec.so`, limpia `glibc`, antepone `$PREFIX/lib` e incorpora `~/.local/bin` y `$PREFIX/bin`.
   - Prueba unitaria de resolución de `current_exe` cuando `/proc/self/exe` simula ser `/system/bin/linker64` y `argv[0]` es `/data/data/com.termux/files/usr/bin/termuxrun`.
   - Con `AGY_ZEROCHAT_ACP=1`, `tools/list` devuelve `[]` y `tools/call` devuelve error.
5. **Instalador (`tests/install_agy.rs`):**
   - En un `HOME` temporal, `termuxrun install` crea `plugin.json`, `mcp_config.json` y `rules/AGENTS.md` válidos; ejecutarlo dos veces es idempotente; `--bashrc` crea `~/.bashrc` y no duplica la línea en ejecuciones sucesivas; `uninstall` limpia el plugin.
6. **Prueba de humo en dispositivo real (Termux de Google Play):**
   - `termuxrun doctor` en verde.
   - `termuxrun install --bashrc`.
   - Abrir `agy` fuera de ZeroChat en un proyecto y pedirle que ejecute un comando compuesto (`git status && python3 --version`) verificando que usa `termuxrun` sin error `fork/exec`.
