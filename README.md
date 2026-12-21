# Warframe helper

This is a simple helper site for warframe.

## Dependencies

This library binds to `liboo2corelinux64.so` on Linux and `oo2core_win64.lib` on Windows. MacOS isn't supported. You can retrieve it by following the instructions here : https://github.com/sehnryr/get-oodle-lib

Building with the `embed` feature also requires Node.js and pnpm. They are not
needed for a normal (non-embed) build.

## Build 

### build ui

```bash
$ cd ui
$ npm install
$ npm run build
```

### build api

```bash
$ cargo build --release
```

### bundle ui with api

The `embed` build compiles the frontend automatically:

```bash
$ cargo build --release --features embed
```

1. runs `pnpm install --frozen-lockfile` and `pnpm run build` in `ui/`;
2. removes `ui/dist/data` and `ui/dist/locale` after the Vite build, because
   they are runtime-generated site files and must not be packaged into the
   executable;
3. lets `rust-embed` package only the SPA assets from `ui/dist` into the
   `wf_api` executable.

The `data/` and `locale/` files keep their previous runtime generation flow: the
service downloads the public export and game language tables, then publishes the
generated data set and language tables below the configured site root. The
`/data/...` and `/locale/...` routes serve them from there as usual.

Notes for the embed build:

- Cargo caches build-script runs. The frontend rebuilds on a clean embed build
  and whenever the UI build inputs change. To force a rebuild explicitly, run
  `cargo clean -p spa` (or touch `spa/build.rs`) and build again.
- `cargo build --features embed` without `--release` uses rust-embed's normal
  debug behaviour (assets are read from `ui/dist` at runtime). Use `--release`
  for an executable with the SPA embedded.

### Run

```bash
$ ./target/release/wf_api serve
```

<!-- TODO: ADD MORE DOCUMENT -->

## TODO

- [X] CLI for generating configurations
- [X] Warframe world state api
- [X] World state ui
- [ ] User management api (create new user, delete user, change password, change role)
- [ ] User management web interface
- [ ] Translations for mods
- [ ] User inventory
- [ ] CLI for restore admin credentials
