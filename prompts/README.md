# Guía de Construcción por Fases (Spec-Driven Development)

Esta carpeta contiene los prompts exactos para construir, auditar o recrear la aplicación completa desde cero utilizando un agente de programación (Claude Code, Gemini, OpenCode, Cursor, Codex CLI, etc.).

## Requisitos Previos en la Raíz del Repositorio
Asegúrate de que en la raíz del proyecto estén presentes estos cuatro archivos antes de lanzar la Fase 1:
1. `SPEC.md` — Arquitectura técnica **Local-First & Zero-Cloud-AI**.
2. `UI_SPEC.md` — Sistema de diseño visual **Mercado Fresco Pop** (Bento Grid en Svelte 5).
3. `AGENTS.md` — Guardarraíles de calidad en Rust (cero `.unwrap()`, `clippy` estricto, separación de capas).
4. `progress.md` — Lista de control persistente en disco entre sesiones.

## Flujo Recomendado entre Fases
1. Abre una **sesión limpia** en tu agente de código.
2. Pásale el contenido del archivo de la fase correspondiente (`01-...` hasta `05-...`).
3. Espera a que `cargo fmt`, `cargo clippy -- -D warnings` y `cargo test --workspace` terminen en verde y se marque `progress.md`.
4. Haz un `git commit` del estado limpio, **borra el contexto de la conversación (`/clear`)** y pasa a la siguiente fase.
