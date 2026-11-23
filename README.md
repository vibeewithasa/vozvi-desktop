# vozvi-desktop

Aplicacion de escritorio de Vozvi: asistencia durante entrevistas mediante captura del audio de salida, transcripcion local (ES/EN) y conexion a la IA elegida por el usuario.

## Stack aprobado

- Tauri 2, Rust, React 19, TypeScript y Vite
- Windows 11 x64 nativo; captura futura con WASAPI Loopback
- STT local ES/EN (Moonshine, candidato pendiente de benchmark)
- Persistencia local futura: SQLite (rusqlite)
- UX: Quiet Utility

## Estado

Fase F0-03: scaffold compilable. Una ventana "Vozvi" con una pantalla minima que consulta al backend Rust (comando `app_info`). Sin captura de audio, STT, SQLite, conectores de IA ni autenticacion.

## Requisitos

- Node >= 22.12 (probado con 22.16)
- pnpm 10.34.9 via corepack (version fijada en `packageManager`; no requiere instalacion global): usar `corepack pnpm ...`
- Rust stable, target `x86_64-pc-windows-msvc`
- Visual Studio Build Tools (Desktop C++ y Windows SDK) y WebView2 Runtime

## Desarrollo

```powershell
corepack pnpm install
corepack pnpm tauri dev          # app en modo desarrollo
corepack pnpm typecheck          # TypeScript
corepack pnpm build              # build del frontend
corepack pnpm tauri build --no-bundle   # binario release, sin instalador
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

No hay linter de frontend configurado todavia.