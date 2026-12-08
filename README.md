# beatstep

A song-driven procedural platformer. Drop in an audio file; the engine finds the beats, bars and sections and builds a level whose jumps land on the music.

- `spec/` holds the full engine specification (spec set 1.0.0). It is the source of truth; start with `spec/00-README.md`.
- The engine is a Rust core (compiled to native for tools and tests, and to WebAssembly for the browser) plus a TypeScript web app.

Build status by milestone is tracked in `docs/STATUS.md` once milestones land.
