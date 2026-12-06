# Task entrypoint (from the ohmyrust skill). Mirrors what CI runs.
# Tests need TEST_DATABASE_URL: a Postgres where the user can create databases.

default:
  @just --list

fmt:
  cargo fmt --all

check:
  cargo fmt --check
  cargo clippy --workspace --all-targets --locked -- -D warnings

test:
  cargo test --workspace --locked

# Zero-compile anti-pattern scan; needs the ohmyrust skill checked out (OHMYRUST=path/to/skills/ohmyrust).
audit:
  node "$OHMYRUST/scripts/audit.mjs" --cwd . --exclude desktop,mobile,e2e

# Supply-chain checks (install cargo-deny / cargo-audit / cargo-machete first).
deps:
  cargo deny check
  cargo audit
  cargo machete
