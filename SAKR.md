# Sakr Agent — Rust documentation policy

- Before implementing or changing Rust code that uses an external crate,
  use the `rust-docs` MCP server to check the current crate documentation.

- Prefer these tools:
  - `mcp__rust-docs__search_crates`
  - `mcp__rust-docs__get_crate_documentation`
  - `mcp__rust-docs__get_type_info`
  - `mcp__rust-docs__get_feature_flags`
  - `mcp__rust-docs__get_crate_versions`
  - `mcp__rust-docs__search_symbols`
  - `mcp__rust-docs__get_source_code`

- Verify the exact crate version from `Cargo.toml` and `Cargo.lock`.
- Do not invent APIs, method signatures, feature flags, or version numbers.
- Preserve Rust identifiers, paths, and code exactly.
- Answer in the user's language, but do not translate Rust identifiers.
- If documentation conflicts with the local compiler or tests, report the conflict
  and rely on compiler/test output.
