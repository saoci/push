# Repository Guidelines

## Project Structure

- `backend/src/main.rs` starts the Rust service and registers Axum routes. Keep handlers in `api/`, channel integrations in `delivery/`, and PostgreSQL operations in `store/`. The database schema lives in `schema.sql`.
- `frontend/src/` contains the React and TypeScript console. Put screens in `pages/`, shared Kumo controls in `components/`, and reusable hooks in `hooks/`. Use `api.ts` for requests and `styles.css` for shared styles.
- Update `docs/api.md` when changing public endpoints and `README.md` when changing deployment.

## Build and Development

Run these commands from the repository root.

```sh
(cd frontend && npm ci && npm run build)
(cd backend && cargo run --locked)
```

The first command installs locked dependencies, checks TypeScript, and builds `frontend/dist/`. Rust embeds these assets at compile time. Build the frontend before running a release build with `(cd backend && cargo build --release --locked)`.

The backend defaults to `127.0.0.1:3000`. For live UI updates, run `(cd frontend && npm run dev)` in another terminal. Vite proxies API and WebSocket traffic to the backend.

## Coding Style

Use four-space indentation and rustfmt for Rust. Use `snake_case` for functions and modules and `PascalCase` for types. In TypeScript, use two spaces, double quotes, and no trailing semicolons. Name component files like `ChannelFields.tsx` and hooks like `useLive.ts`.

## Testing

Run these checks from `backend/`. Use a dedicated PostgreSQL test database with schema creation privileges. Tests prefer `TEST_DATABASE_URL` and otherwise use `DATABASE_URL` from the environment or root `.env`.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Add Rust or Tokio tests in `src/tests.rs`, the relevant `src/tests/` module, or alongside the implementation. Name tests after observable behavior, such as `invalid_fanout_is_atomic`. Use temporary databases and loopback listeners. For UI changes, run the frontend build and exercise the affected flow manually.

## Commits and Pull Requests

Use short, action-oriented subjects such as `Validate webhook targets before dispatch`. Documentation commits may use `docs:`. Reserve `Release vX.Y.Z` for releases.

Describe the change and verification steps in each PR. Link related issues and include screenshots for visible changes. Run checks locally because Docker CI runs only on published releases. Keep credentials, `data/`, and generated build artifacts out of Git.
