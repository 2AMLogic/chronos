# Contributing

## The one hard rule: written from scratch, and MIT-clean

`chronos` is released under MIT. Everything in this repository is written from
scratch from published format specifications, peer-reviewed papers, textbooks,
and our own measurements. No code, comments, lookup tables, error messages, or
test fixtures are copied or transliterated from another timing analyzer or
characterizer.

| Source | Licence | Rule |
|---|---|---|
| Published STA/RC-delay papers (Elmore, Rubinstein-Penfield-Horowitz, PRIMA/Arnoldi), IEEE 1481 (SPEF), IEEE 1497 (SDF), open Liberty format manuals | n/a | Read freely; cite the paper or clause in the implementing module |
| Open-PDK `.lib` files (`sky130`, `gf180mcu`, `ihp-sg13g2`, `asap7`) | Apache-2.0 / BSD | Fetch by pinned reference for integration/regression tests |
| OpenSTA, LibreCell (`lctime`) | GPL-3.0 | Run as external black-box programs only. Source strictly through the spec route below |

## The spec route for copyleft sources

1. **A spec issue names the source.** Title starts with `Spec:` and records the
   project, revision, and licence.
2. **The reading session writes only the spec.** Its PR touches `docs/specs/`
   and `docs/sources.md` only — zero Rust code, tests, or fixtures.
3. **The spec holds behaviour, not expression.** Mathematical definitions,
   observable semantics, file grammar, edge cases, and defaults — zero code
   excerpts or mirrored identifiers.
4. **A separate session reviews the spec** before merge.
5. **Implementing sessions read the spec, never the copyleft source.**

## Standards

- Rust stable; `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` must pass.
- Permissively licensed crates.io dependencies only (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0).
