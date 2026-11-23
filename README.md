# vozvi-desktop

Aplicacion de escritorio de Vozvi: asistencia durante entrevistas mediante captura del audio de salida, transcripcion local (ES/EN) y conexion a la IA elegida por el usuario.

## Stack aprobado

- Tauri 2, Rust, React, TypeScript y Vite
- Windows 11 x64 nativo; captura futura con WASAPI Loopback
- STT local ES/EN (Moonshine, candidato pendiente de benchmark)
- Persistencia local: SQLite (rusqlite)
- UX: Quiet Utility

## Estado

Fase F0 (fundacion). Repositorio inicial: aun no hay codigo ni scaffolding. Sin despliegues ni migraciones.

## Desarrollo

Ruta local: `C:\Projects\Vozvi\vozvi-desktop`. Multirepo: este repositorio es independiente de su par (vozvi-desktop / vozvi-api). Tras el commit inicial en `main`, el trabajo se hace en ramas.
