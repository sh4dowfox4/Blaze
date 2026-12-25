# Code style

STLauncher uses the standard Rust formatting conventions with a 100-character line width.
The workspace formatting settings are stored in `rustfmt.toml`.

Before submitting code changes, run these commands from the workspace root:

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
```

## Readability guidelines

- Prefer four spaces for indentation and let `rustfmt` handle alignment.
- Keep functions focused; extract a helper when it makes the intent clearer.
- Use descriptive names for values that live beyond a single short expression.
- Put multi-step conditions, iterator chains, and `match` branches on separate lines.
- Keep UI layout code structured by visual section rather than nesting unrelated controls.
- Preserve existing behavior when making formatting or refactoring changes.
- Avoid `unwrap()` for file, network, and user-controlled input operations. Use `Result`, `?`,
  or explicit error handling where failure is possible.
- Do not change authentication, token storage, launch planning, or installer behavior as part of
  unrelated UI cleanup.

Prefer small, reviewable changes over broad rewrites.

The server-focused UI currently uses the stock dark theme. Do not reintroduce
customization controls unless explicitly requested; keep visual changes scoped
and avoid changing launch/authentication behavior as part of UI work.
