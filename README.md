# Optimizador PC (Rust v5.0)

Herramienta nativa para Windows 10/11 reescrita completamente en **Rust**, con ventana principal **frosted glass** (`eframe`/`egui` + desenfoque nativo Win32), bandeja del sistema y **widget flotante nativo Win32** (`UpdateLayeredWindow`) con gráficos de torta antialiasing.

## Características

- **Panel en vivo**: CPU, RAM, GPU, disco del sistema y Modo Turbo con telemetría en segundo plano sin bloqueos.
- **Widget flotante nativo Win32** (`src/widget_win32.rs`):
  - Renderizado ARGB 32-bit con esquinas redondeadas reales por píxel (sin OpenGL ni `winit`).
  - 5 gráficos de torta concéntricos (`CPU`, `RAM`, `GPU`, temperatura y discos), velocidad de red (`↓`) y pulsador verde para liberar la RAM caché (`NtSetSystemInformation`).
  - Arrastre suave nativo (`HTCAPTION`), posición persistida en `optimizador_ajustes.json`, modo minimizado compacto (`204 × 38`) y botones de abrir panel, minimizar/restaurar y cerrar.
- **Sistema y dual channel**: diagnóstico de hardware mediante WMI, detección real del disco de sistema (`MSFT_Partition`), estado de RAM (single/dual channel, XMP/EXPO), optimización de disco C: y creación de puntos de restauración.
- **Optimización reversible**: ajustes de rendimiento con respaldo en `optimizador_respaldo.json` (compatible con versiones anteriores) y botón para revertir cambios.
- **Procesos y Arranque**: cierra procesos por consumo de RAM, aplica prioridad alta y habilita/deshabilita programas de inicio mediante `StartupApproved`.
- **Mis juegos**: detección automática de juegos abiertos para aplicar prioridad alta y Modo Turbo.
- **Audio**: control directo de volumen maestro y silencio (Core Audio COM), desactivación de ducking en llamadas y reinicio de servicios de audio.
- **Bandeja del sistema**: icono dinámico (verde / naranja en Modo Turbo), menú contextual inmediato (`MenuEvent::set_event_handler`) y cierre limpio total.
- **Sin dependencias legacy**: un solo ejecutable nativo (`OptimizadorPC.exe`, ~3.4 MB) con manifiesto UAC integrado.

## Compilar

Requisitos: Rust toolchain (MSVC en Windows).

```bash
cargo build --release
```

El ejecutable optimizado se genera en `target\release\OptimizadorPC.exe`.

## Instalar

Copia `target\release\OptimizadorPC.exe` en `%LOCALAPPDATA%\Programs\OptimizadorPC\` y crea un acceso directo apuntando al binario. Para inicio automático con Windows, actívalo desde la pestaña **Ajustes**.

## Estructura del proyecto

- `src/main.rs` — punto de entrada, instancia única y ventana principal transparente.
- `src/ui.rs` — interfaz principal glass con 8 pestañas (`eframe`/`egui`).
- `src/widget_win32.rs` — widget flotante independiente Win32 (`UpdateLayeredWindow`).
- `src/win32.rs` — blur-behind DWM, CPU/RAM, purga de caché RAM, Core Audio y utilidades Win32.
- `src/telemetry.rs` — hilos de telemetría rápida (1 s) y WMI (GPU/temperatura).
- `src/hardware.rs` — diagnóstico de hardware, GPU VRAM, discos y dual channel.
- `src/tweaks.rs` — optimizaciones reversibles, planes de energía, temporales, defrag/TRIM y punto de restauración.
- `src/processes.rs` — listado de procesos y vigilancia de juegos.
- `src/startup.rs` — programas de arranque (`StartupApproved`).
- `src/autostart.rs` — tarea programada `OptimizadorPC`.
- `src/tray.rs` — icono y menú contextual de la bandeja del sistema.
- `src/config.rs` / `src/models.rs` — configuración JSON, respaldo y modelos de datos.
- `build.rs` — icono y manifiesto UAC `requireAdministrator`.

## Notas

- Liberar la RAM caché y modificar ajustes del sistema requiere permisos de administrador (el ejecutable los solicita automáticamente vía manifiesto UAC).
- Los archivos de configuración (`optimizador_ajustes.json` y `optimizador_respaldo.json`) se guardan junto al ejecutable.
