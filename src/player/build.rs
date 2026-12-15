//! libmpv FFI (spec §5.1): bindgen over `mpv/client.h` + `mpv/render.h` +
//! `mpv/render_gl.h`, found through pkg-config `mpv` — which also emits the
//! `cargo:rustc-link-lib=mpv` + `-L` that nixpkgs auto-rpaths (same mechanism the
//! `khronos-egl` `static` feature relies on for libEGL; see `docs/player/modules/gfx-egl.md`). The flake's `liascape-player` derivation carries `pkg-config` +
//! `rustPlatform.bindgenHook` (libclang) for this.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    lwe_link();
    switcher_link();
    // libmpv's PipeWire output must bind the player's own `pw_thread_loop_stop`
    // (`src/mpv/pw_loop_stop.rs`) through the global scope, ahead of libpipewire's.
    println!(
        "cargo::rustc-link-arg-bin=liascape-player=-Wl,--export-dynamic-symbol=pw_thread_loop_stop"
    );
    let mpv = pkg_config::Config::new()
        .atleast_version("2.0") // client API 2.x (mpv ≥ 0.35): render API + volume-gain
        .probe("mpv")
        .expect("pkg-config: libmpv (mpv.pc) not found — need mpv dev headers");

    let mut builder = bindgen::Builder::default()
        .header_contents(
            "liascape_mpv_wrapper.h",
            "#include <mpv/client.h>\n#include <mpv/render.h>\n#include <mpv/render_gl.h>\n",
        )
        .allowlist_function("mpv_.*")
        .allowlist_type("mpv_.*")
        .allowlist_var("MPV_.*")
        // C enums as plain integer constants in a module per enum: a value libmpv adds
        // later (a new event id, a new end-file reason) can never be UB the way an
        // out-of-range Rust `enum` would be.
        .default_enum_style(bindgen::EnumVariation::ModuleConsts)
        .layout_tests(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));
    for inc in &mpv.include_paths {
        builder = builder.clang_arg(format!("-I{}", inc.display()));
    }
    let bindings = builder
        .generate()
        .expect("bindgen over mpv/client.h + render.h + render_gl.h failed");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("mpv_bindings.rs");
    bindings.write_to_file(&out).expect("write mpv_bindings.rs");
}

/// `liascape-switcher` alone links fontconfig (its titles' fonts and their fallbacks:
/// `src/bin/liascape-switcher/text.rs`), found through pkg-config like libmpv; the other binaries never do.
fn switcher_link() {
    let fc = pkg_config::Config::new()
        .cargo_metadata(false)
        .probe("fontconfig")
        .expect("pkg-config: fontconfig (fontconfig.pc) not found — need fontconfig dev headers");
    let bin = "liascape-switcher";
    for dir in &fc.link_paths {
        println!("cargo::rustc-link-arg-bin={bin}=-L{}", dir.display());
    }
    println!("cargo::rustc-link-arg-bin={bin}=-lfontconfig");
}

/// Feature `lwe` (default on): only `liascape-scene-worker` links LWE's core — the
/// compositor binary never does (`rustc-link-arg-bin`). The core is `$LIASCAPE_LWE_CORE_DIR/lib`:
/// the flake's `lwe-core` (its devShell and the `liascape-player` package set it), or
/// `scripts/lwe.sh build` (`build/lwe-core`). The worker's RUNPATH is that dir, or
/// `$LIASCAPE_LWE_RPATH` when set (`install.sh`: `$ORIGIN/../../lib/liascape`, the core installed in lib/liascape/ beside
/// libexec/liascape/; `$ORIGIN` when the executables sit in lib/liascape/ too, as in the Arch package).
/// A RUNPATH into the Nix store is rooted ([`root_core`]).
fn lwe_link() {
    println!("cargo::rerun-if-env-changed=LIASCAPE_LWE_CORE_DIR");
    println!("cargo::rerun-if-env-changed=LIASCAPE_LWE_RPATH");
    if env::var_os("CARGO_FEATURE_LWE").is_none() {
        return;
    }
    let dir = env::var("LIASCAPE_LWE_CORE_DIR").ok().filter(|d| !d.is_empty());
    let Some(dir) = dir else {
        panic!(
            "feature `lwe` (on by default) needs LWE's core: build inside the repo's devShell \
             (`nix develop` sets LIASCAPE_LWE_CORE_DIR), or run `bash scripts/lwe.sh fetch prepare \
             build` and set LIASCAPE_LWE_CORE_DIR to the directory it prints (the one holding lib/), \
             or build without it (`--no-default-features`) — liascape-scene-worker then plays \
             synthetic scenes only"
        );
    };
    let so = std::path::Path::new(&dir).join("lib/liblinux-wallpaperengine-core.so");
    if !so.exists() {
        panic!(
            "LIASCAPE_LWE_CORE_DIR={dir} has no lib/liblinux-wallpaperengine-core.so — run \
             `bash scripts/lwe.sh fetch prepare build` (or point it at the flake's lwe-core)"
        );
    }
    println!("cargo::rerun-if-changed={}", so.display());
    let rpath = env::var("LIASCAPE_LWE_RPATH")
        .ok()
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| format!("{dir}/lib"));
    let bin = "liascape-scene-worker";
    println!("cargo::rustc-link-arg-bin={bin}=-L{dir}/lib");
    println!("cargo::rustc-link-arg-bin={bin}=-llinux-wallpaperengine-core");
    println!("cargo::rustc-link-arg-bin={bin}=-Wl,-rpath,{rpath}");
    if rpath == format!("{dir}/lib") {
        root_core(&dir);
    }
}

/// The link [`root_core`] keeps beside the binaries (`<target>/<profile>/`).
const CORE_ROOT: &str = "lwe-core-gcroot";

/// A worker whose RUNPATH names a Nix store path works only while that path lives, and nothing
/// else roots the devShell's `lwe-core`: a garbage collection takes it and every worker of the
/// build exits 127 (the loader can't open the core). So the build that bakes the path in roots it,
/// as an indirect root `<target>/<profile>/lwe-core-gcroot` → the core: it lives as long as that
/// build dir, and the next build against another core (a new pin) re-points it, so an old core is
/// freed once no build dir names it. A Nix sandbox build has no `nix-store` on PATH and needs none
/// (the package's closure holds the core). Guard: `tests/lwe_build.rs::worker_build_roots_its_core`.
fn root_core(dir: &str) {
    let Some(store_path) = store_path_of(dir) else {
        return; // `scripts/lwe.sh build`'s dir: nothing collects it
    };
    let Some(out) = env::var_os("OUT_DIR") else {
        return;
    };
    // OUT_DIR = <target>/<profile>/build/<package>-<hash>/out
    let Some(profile) = Path::new(&out).ancestors().nth(3) else {
        return;
    };
    let link = profile.join(CORE_ROOT);
    match Command::new("nix-store")
        .arg("--add-root")
        .arg(&link)
        .arg("--realise")
        .arg(&store_path)
        .output()
    {
        // No `rerun-if-changed` on the link: cargo reads its own mtime, which this run just moved, so
        // every build would run this script and relink the crate again.
        Ok(o) if o.status.success() => {}
        Ok(o) => println!(
            "cargo::warning=could not root the LWE core {store_path} at {} (a Nix garbage collection \
             would leave liascape-scene-worker unable to start): {}",
            link.display(),
            String::from_utf8_lossy(&o.stderr).trim()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => println!("cargo::warning=could not run nix-store to root the LWE core: {e}"),
    }
}

/// `/nix/store/<hash>-<name>` of a path inside the store, else `None`.
fn store_path_of(dir: &str) -> Option<String> {
    let rest = dir.strip_prefix("/nix/store/")?;
    let name = rest.split('/').next().filter(|n| !n.is_empty())?;
    Some(format!("/nix/store/{name}"))
}
