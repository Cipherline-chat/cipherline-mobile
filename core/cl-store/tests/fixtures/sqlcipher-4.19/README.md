# SQLCipher 4.19.0 fixtures

Written by the 0.2.0 store build (`int/2026-11-29-store`, a5d36f4b: rusqlite 0.41.1 →
libsqlite3-sys 0.39.1 → sqlcipher-src 419.0.6 = SQLCipher 4.19.0 / SQLite 3.53.4), schema 20,
with `gen_fixture.rs.txt` run as a `cl-store` example on that commit. They let
`tests/sqlcipher_compat.rs` prove that a newer bundled SQLCipher still opens what shipped builds wrote.

| File | What |
|---|---|
| `store_v419.db` | `Store::open` with the raw key in the generator, 50 messages, checkpointed and closed |
| `store_v419_crash.db` + `-wal` | crash snapshot: row `wal1` exists ONLY in the WAL |
| `rn_compat4.db` | SQLCipher 4 defaults, PBKDF2 passphrase `rn-fixture-passphrase` (the React Native import path) |

Never regenerate these with a newer build: their value is that an OLD build wrote them. Add a new
directory for a new baseline instead.
