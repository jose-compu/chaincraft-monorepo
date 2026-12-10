# Contributing

Read `AGENTS.md` first. Behaviour is defined in `SPEC/`; implementations must match the spec and shared conformance vectors.

## Opt-in pre-push hook

Git does not run hooks from this repository unless you point Git at them:

```bash
git config core.hooksPath .githooks
```

The `pre-push` hook diffs `origin/main` against the commit you are pushing and runs language checks only for paths that changed, using the same rules as CI (`tools/affected-tests.sh`).

Skip a push when you need to:

```bash
git push --no-verify
CHAINCRAFT_SKIP_HOOKS=1 git push
```

CI does not enable hooks. Releases and required checks still run on GitHub.

## Local checks before a pull request

```bash
python3 tools/parity_check.py
cd python && python3 -m pytest tests/
cd rust && cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test --all-features
cd typescript && npm run lint && npm test
```

When you touch `conformance/` or generators, also run `python3 conformance/generate_vectors.py` and confirm `conformance/vectors/` does not drift.

A scheduled workflow on `main` runs the full matrix daily after releases; pull requests still run parity and vector reproducibility on every change.