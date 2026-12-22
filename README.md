# Optimizador PC (Rust v5.0)

Herramienta nativa para Windows 10/11 reescrita completamente en **Rust**, con interfaz oscura estilo glass (`eframe` / `egui`), bandeja del sistema y widget flotante con gráficos de torta.

## Características

- **Panel en vivo**: CPU, RAM, GPU, disco del sistema y Modo Turbo con telemetría en segundo plano sin bloqueos.
- **Widget flotante vertical**: gráficos de torta concéntricos (CPU, RAM, GPU, temperatura y discos), velocidad de red y pulsador rápido para liberar la RAM caché (`NtSetSystemInformation`).
- **Sistema y dual channel**: diagnóstico de hardware mediante WMI, estado de RAM (single/dual channel, XMP/EXPO), optimización de disco C: y creación de puntos de restauración.
- **Optimización reversible**: ajustes de rendimiento con respaldo en `optimizador_respaldo.json` (compatible con versiones anteriores) y botón para revertir cambios.
- **Procesos y Arranque**: cierra procesos por consumo de RAM, aplica prioridad alta y habilita/deshabilita programas de inicio mediante `StartupApproved`.
- **Mis juegos**: detección automática de juegos abiertos para aplicar prioridad alta y Modo Turbo.
- **Audio**: control directo de volumen maestro y silencio (Core Audio COM), desactivación de ducking en llamadas y reinicio de servicios de audio.
- **Sin dependencias legacy**: un solo ejecutable nativo (`OptimizadorPC.exe`, ~3.3 MB) con manifiesto UAC integrado.

## Compilar

Requisitos: Rust toolchain (MSVC en Windows).

```bash
cargo build --release
```

El ejecutable optimizado se genera en `target\release\OptimizadorPC.exe`.

## Instalar

Copia `target\release\OptimizadorPC.exe` en `%LOCALAPPDATA%\Programs\OptimizadorPC\` y crea un acceso directo apuntando al binario. Para inicio automático con Windows, actívalo desde la pestaña **Ajustes**.

## Notas

- Liberar la RAM caché y modificar ajustes del sistema requiere permisos de administrador (el ejecutable los solicita automáticamente vía manifiesto UAC).
- Los archivos de configuración (`optimizador_ajustes.json` y `optimizador_respaldo.json`) se guardan junto al ejecutable.
