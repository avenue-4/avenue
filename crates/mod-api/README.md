# avenue-mod-api

The API an [Avenue 4](https://avenue4.dev) code mod is written against: the `Hooks` trait, the events, the hosts
split by thread, commands, Parts, attachments, the `Registrar`, the wire encoding and `export!`.

The crate depends on nothing (the optional `serde` feature is for the game) and holds no state, so the same source
builds for the game and for `wasm32-unknown-unknown`.

## Use it in a mod

```toml
[dependencies]
avenue-mod-api = "0.0.1"
```

```rust,ignore
use avenue_mod_api::{Hook, Hooks, Registrar};

#[derive(Default)]
struct MyMod;

impl Hooks for MyMod {
    fn register(&self, registrar: &mut dyn Registrar) {
        registrar.subscribe(Hook::Enabled);
    }
}

avenue_mod_api::export!(MyMod);
```

Commit your `Cargo.lock`: the registry builds a mod with `cargo build --locked`. While the crate is on `0.0.x`, a
caret requirement such as `"0.0.1"` matches that exact version only, so a mod moves to a new release by editing its
`Cargo.toml`.

The official mods are complete examples, each with its own repository and tests:

- [autosave](https://github.com/avenue-4/autosave)
- [community-fixes](https://github.com/avenue-4/community-fixes)
- [visual-clarity](https://github.com/avenue-4/visual-clarity)
- [giant-city](https://github.com/avenue-4/giant-city)

The guides at [avenue4.dev/docs](https://avenue4.dev/docs) cover the manifest, the hooks, settings, save data and
publishing a mod.

## Versions

| Crate version | API line |
|---|---|
| `0.0.1` | 1.1 |

A mod declares the API line it was built for in `mod.toml` (`api = "1.1"`), and the game checks it before it loads
the mod.

## Where it comes from

The crate lives in the Avenue engine repository (`crates/mod-api`) and is published from there, so the game and the
mods always build against the same source.

## License

GPL-3.0-or-later, the same as the engine. See [LICENSE](LICENSE).
