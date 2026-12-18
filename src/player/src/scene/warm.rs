//! Whether a scene's shader work is already in the caches: the warm mark a scene worker leaves
//! after a load (`docs/player/modules/scene-worker.md` § The prewarm). A first-ever load pays for
//! the core's WE text passes, glslang + SPIRV-Cross and the driver's compile and link; once one
//! load did that work both shader caches hold it, and the mark lets a prewarm skip the scene
//! before it makes a GL context.
//!
//! The mark lives beside the core's text cache (`<lwe_dir>/warm/<fnv64 of the key>`, holding the
//! key itself, so a collision reads as not warm). The key names everything that changes the
//! shaders a build compiles or where they are kept: the core library (path, size, mtime), the
//! NVIDIA kernel module's version (a driver update drops NVIDIA's cache), the driver's cache
//! variables, the scene's files, WE's shaders folder and the user properties (combos can follow
//! them). What it can't see — someone emptying NVIDIA's cache folder by hand — makes a load
//! cold once, never wrong. Guards: the unit tests below, `tests/scene.rs`
//! `real_scene_prewarm_marks_the_scene_warm`.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// What a file is, for a key: its size and modification time, or `-` when missing.
fn stamp(p: &Path) -> String {
    match std::fs::metadata(p) {
        Ok(m) => format!("{}:{}.{}", m.len(), m.mtime(), m.mtime_nsec()),
        Err(_) => "-".into(),
    }
}

/// What a folder of files is, for a key: how many files and a hash of every file's path in it,
/// size and modification time, sorted (a file rewritten in place leaves its folder's own time
/// alone, and an older one rewritten leaves the tree's newest time alone). WE's shaders folder: a
/// few hundred files, about a millisecond. Guard: `an_edited_shader_is_another_key`.
pub(crate) fn tree_stamp(dir: &Path) -> String {
    let mut files = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                todo.push(e.path());
            } else {
                // a linked file stamps as its target, which is what a reader opens through it
                // (a linked folder stays the link: never walked)
                let m = if m.file_type().is_symlink() {
                    std::fs::metadata(e.path()).ok().filter(|t| t.is_file()).unwrap_or(m)
                } else {
                    m
                };
                let rel = e.path().strip_prefix(dir).map(Path::to_path_buf).unwrap_or_default();
                let (len, t, ns) = (m.len(), m.mtime(), m.mtime_nsec());
                files.push(format!("{} {len}:{t}.{ns}", rel.display()));
            }
        }
    }
    if files.is_empty() {
        return "-".into();
    }
    files.sort();
    let hash = crate::scene::loudness_estimate::fnv64(files.join("\n").as_bytes());
    format!("{}:{hash:016x}", files.len())
}

/// The key of a load of `dir` with WE's assets `assets`, user `props`, by the core `core`
/// (its library's path; `None` = no core: the synthetic test scenes) under the driver
/// `driver` ([`driver`]). The environment parts are passed in so a test can vary them.
pub fn key(
    dir: &Path,
    assets: Option<&Path>,
    props: &Map<String, Value>,
    core: Option<&Path>,
    driver: &str,
    cache_env: &[(&str, Option<String>)],
) -> String {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let mut k = String::from("warm 1\n");
    match core {
        Some(c) => k += &format!("core {} {}\n", c.display(), stamp(c)),
        None => k += "core -\n",
    }
    k += &format!("driver {}\n", driver.trim());
    for (name, v) in cache_env {
        k += &format!("env {name}={}\n", v.as_deref().unwrap_or("-"));
    }
    // every file of the scene's folder: `project.json`, `scene.pkg`, and what a scene keeps
    // loose (its own shaders, materials, effects) — Guard:
    // `an_edited_loose_scene_shader_is_another_key`
    k += &format!("scene {} {}\n", dir.display(), tree_stamp(&dir));
    match assets {
        Some(a) => k += &format!("assets {} {}\n", a.display(), tree_stamp(&a.join("shaders"))),
        None => k += "assets -\n",
    }
    // sorted, so the same properties in another order are the same load
    let sorted: BTreeMap<&String, &Value> = props.iter().collect();
    k += &format!(
        "props {}\n",
        serde_json::to_string(&sorted).unwrap_or_default()
    );
    k
}

/// The NVIDIA kernel module's version (`/sys/module/nvidia/version`), "" elsewhere.
pub fn driver() -> String {
    std::fs::read_to_string("/sys/module/nvidia/version").unwrap_or_default()
}

/// The driver variables that move or turn off its shader cache, as this process has them.
pub fn cache_env() -> Vec<(&'static str, Option<String>)> {
    [
        crate::gfx::shader_cache::PATH_ENV,
        crate::gfx::shader_cache::ENABLE_ENV,
        "MESA_SHADER_CACHE_DIR",
        "MESA_SHADER_CACHE_DISABLE",
    ]
    .into_iter()
    .map(|n| (n, std::env::var(n).ok()))
    .collect()
}

/// Where the mark of `key` lives under the core's text cache `lwe_dir`.
pub fn mark_path(lwe_dir: &Path, key: &str) -> PathBuf {
    lwe_dir.join("warm").join(format!(
        "{:016x}",
        crate::scene::loudness_estimate::fnv64(key.as_bytes())
    ))
}

/// `key`'s mark is there and names this key.
pub fn is_warm(lwe_dir: &Path, key: &str) -> bool {
    std::fs::read_to_string(mark_path(lwe_dir, key)).is_ok_and(|k| k == key)
}

/// After a build: mark `built` (the key taken before it) only if the scene still has that key
/// (`now`, taken after it) — a scene whose files changed meanwhile was built as its old version,
/// and a mark naming the new one would let a prewarm skip work nobody did. `Ok(true)` = marked.
/// Guard: `only_the_version_built_is_marked`.
pub fn mark_built(lwe_dir: &Path, built: &str, now: &str) -> std::io::Result<bool> {
    if built != now {
        return Ok(false);
    }
    mark(lwe_dir, built).map(|()| true)
}

/// Leave `key`'s mark (a temp file renamed over it, so a reader never sees half a key).
pub fn mark(lwe_dir: &Path, key: &str) -> std::io::Result<()> {
    let p = mark_path(lwe_dir, key);
    let parent = p.parent().unwrap_or(lwe_dir);
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.{}",
        std::process::id(),
        p.file_name().unwrap().to_string_lossy()
    ));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(key.as_bytes())?;
    drop(f);
    std::fs::rename(&tmp, &p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("warm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn props(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn a_mark_holds_for_its_key_only() {
        let root = tmp("mark");
        let scene = root.join("scene");
        std::fs::create_dir_all(&scene).unwrap();
        std::fs::write(scene.join("project.json"), "{}").unwrap();
        let cache = root.join("cache");
        let env = [("X", None)];
        let k = key(&scene, None, &Map::new(), None, "595.1\n", &env);
        assert!(!is_warm(&cache, &k));
        mark(&cache, &k).unwrap();
        assert!(is_warm(&cache, &k));
        // the same properties in another order are the same load
        let a = key(
            &scene,
            None,
            &props(json!({"a": 1, "b": 2})),
            None,
            "595.1",
            &env,
        );
        let b = key(
            &scene,
            None,
            &props(json!({"b": 2, "a": 1})),
            None,
            "595.1",
            &env,
        );
        assert_eq!(a, b);
        // anything that changes what the build compiles, or where the driver keeps it, is
        // another key
        for other in [
            key(&scene, None, &props(json!({"a": 1})), None, "595.1", &env),
            key(&scene, None, &Map::new(), None, "596.0", &env),
            key(
                &scene,
                None,
                &Map::new(),
                None,
                "595.1",
                &[("X", Some("/elsewhere".into()))],
            ),
            key(&scene, Some(&root), &Map::new(), None, "595.1", &env),
            key(
                &scene,
                None,
                &Map::new(),
                Some(&scene.join("project.json")),
                "595.1",
                &env,
            ),
        ] {
            assert_ne!(other, k);
            assert!(!is_warm(&cache, &other), "{other}");
        }
        // the scene changed on disk (an update): cold again
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(scene.join("project.json"), "{\"v\": 2}").unwrap();
        assert!(!is_warm(
            &cache,
            &key(&scene, None, &Map::new(), None, "595.1", &env)
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A WE update that rewrites one shader in place leaves its folder's own time alone: the key
    /// still moves. Nothing changed: the same key.
    #[test]
    fn an_edited_shader_is_another_key() {
        let root = tmp("shaders");
        let scene = root.join("scene");
        let assets = root.join("assets");
        std::fs::create_dir_all(&scene).unwrap();
        std::fs::create_dir_all(assets.join("shaders/effects")).unwrap();
        std::fs::write(assets.join("shaders/effects/blur.frag"), "a").unwrap();
        let k = |assets: &Path| key(&scene, Some(assets), &Map::new(), None, "", &[]);
        let before = k(&assets);
        assert_eq!(k(&assets), before, "nothing changed");
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(assets.join("shaders/effects/blur.frag"), "b").unwrap();
        assert_ne!(k(&assets), before, "a shader rewritten in place");
        // an older shader rewritten (same size) while a newer one stays the tree's newest
        std::fs::write(assets.join("shaders/old.vert"), "x").unwrap();
        let old = std::fs::File::options()
            .write(true)
            .open(assets.join("shaders/old.vert"))
            .unwrap();
        old.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100))
            .unwrap();
        drop(old);
        let before = k(&assets);
        std::fs::write(assets.join("shaders/old.vert"), "y").unwrap();
        let old = std::fs::File::options()
            .write(true)
            .open(assets.join("shaders/old.vert"))
            .unwrap();
        old.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(150))
            .unwrap();
        drop(old);
        assert_ne!(k(&assets), before, "an older shader rewritten under a newer one");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A scene whose files changed while it was built is not marked: the mark would name the
    /// new version, which nothing built. Unchanged: marked.
    #[test]
    fn only_the_version_built_is_marked() {
        let root = tmp("built");
        assert!(!mark_built(&root, "v1", "v2").unwrap(), "changed during the build");
        assert!(!is_warm(&root, "v1") && !is_warm(&root, "v2"));
        assert!(mark_built(&root, "v1", "v1").unwrap());
        assert!(is_warm(&root, "v1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A scene's own loose shader (outside `scene.pkg`) rewritten: another key.
    #[test]
    fn an_edited_loose_scene_shader_is_another_key() {
        let root = tmp("loose");
        let scene = root.join("scene");
        std::fs::create_dir_all(scene.join("shaders")).unwrap();
        std::fs::write(scene.join("project.json"), "{}").unwrap();
        std::fs::write(scene.join("shaders/own.frag"), "a").unwrap();
        let k = || key(&scene, None, &Map::new(), None, "", &[]);
        let before = k();
        assert_eq!(k(), before, "nothing changed");
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(scene.join("shaders/own.frag"), "b").unwrap();
        assert_ne!(k(), before, "the scene's own shader rewritten");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A file linked into the scene stamps as its target: the target changing changes the stamp
    /// (the scene estimate and the warm key follow what the loader reads through the link).
    #[test]
    fn a_linked_files_target_changes_the_stamp() {
        let d = tmp("linked");
        let outside = tmp("linked-target");
        std::fs::write(outside.join("scene.json"), "{}").unwrap();
        std::os::unix::fs::symlink(outside.join("scene.json"), d.join("scene.json")).unwrap();
        let before = tree_stamp(&d);
        std::fs::write(outside.join("scene.json"), r#"{"general": {}}"#).unwrap();
        assert_ne!(tree_stamp(&d), before);
    }

    #[test]
    fn a_mark_naming_another_key_is_not_warm() {
        let root = tmp("collide");
        mark(&root, "one").unwrap();
        std::fs::write(mark_path(&root, "one"), "two").unwrap();
        assert!(!is_warm(&root, "one"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
