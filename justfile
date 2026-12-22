set shell := ["bash", "-euo", "pipefail", "-c"]

# List available recipes
default:
    @just --list

# Run the local simulated dev stack (sim-la7 + linklan-agent + Vite HMR)
dev *args:
    bash scripts/dev-stack.sh {{args}}

# Run repository guardrails and contract schema validation
guard:
    python3 .ci/repo-guard.py && node contracts/scripts/validate-contracts.mjs

# Format, lint, and test the Rust workspace (Linux/WSL2)
api:
    cargo fmt --all -- --check && cargo clippy --workspace -- -D warnings && cargo test --workspace

# Lint, typecheck, test, and build the web console
web:
    bun run --cwd apps/web lint && bun run --cwd apps/web typecheck && bun run --cwd apps/web test && bun run --cwd apps/web build

# Run full-stack virtual LA7-5G simulator verification (Linux/WSL2)
sim:
    bash tools/sim-la7/verify-all.sh

# Generate Swift 6 API models from contracts/openapi.json
ios-models *args:
    node apps/ios/scripts/gen-api-models.mjs {{args}}

# Run fast local verification checks
check: guard api web
    node --test apps/ios/scripts/test-gen-api-models.mjs
