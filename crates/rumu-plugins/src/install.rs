//! External plugin installation (npm packages via `pnpm`) and single-file
//! auto-discovery under `RUMU_HOME/plugins/`.
//!
//! - **Packages**: installed into a dedicated prefix (`RUMU_HOME/plugins/.packages`)
//!   with `--ignore-scripts` and `--config.auto-install-peers=false`, serialized
//!   by an async lock so concurrent installs cannot corrupt the prefix.
//! - **Single files**: `.js`, `.mjs`, `.cjs`, `.py` files directly inside
//!   `RUMU_HOME/plugins/` appear automatically in the plugin list. A sibling
//!   `<name>.web.js` (or `<name>.web.mjs`) is paired as that plugin's web entry
//!   when `initialize` does not return one of its own.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;
use tokio::process::Command;
use tokio::sync::Mutex;

/// Directory under `RUMU_HOME` where single-file plugins live.
pub const PLUGINS_DIR: &str = "plugins";
/// Dedicated pnpm prefix inside `RUMU_HOME/plugins/`.
pub const PACKAGES_SUBDIR: &str = ".packages";
/// Per-plugin persistent data root under `RUMU_HOME`.
pub const PLUGIN_DATA_DIR: &str = "plugin-data";

const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// Serializes pnpm operations on the shared prefix.
static INSTALL_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// One single-file plugin discovered in `RUMU_HOME/plugins/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredFile {
    pub name: String,
    pub argv: Vec<String>,
    pub file: PathBuf,
    pub web: Option<PathBuf>,
}

/// Resolved launch details of an installed npm plugin package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPackage {
    pub argv: Vec<String>,
    pub dir: PathBuf,
    pub web: Option<PathBuf>,
    pub version: Option<String>,
}

/// The pnpm prefix directory (`RUMU_HOME/plugins/.packages`).
pub fn packages_dir(home: &Path) -> PathBuf {
    home.join(PLUGINS_DIR).join(PACKAGES_SUBDIR)
}

/// Persistent data directory for plugin `name` (`RUMU_HOME/plugin-data/<name>`).
pub fn plugin_data_dir(home: &Path, name: &str) -> PathBuf {
    home.join(PLUGIN_DATA_DIR).join(name)
}

/// Whether `name` is a valid plugin name (1–64 of `[A-Za-z0-9_-]`).
pub fn valid_plugin_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Derive a valid default plugin name from an npm package name (e.g.
/// `@scope/rumu-plugin-dice` → `scope-rumu-plugin-dice`).
pub fn default_plugin_name(pkg: &str) -> String {
    let trimmed = pkg.trim().trim_start_matches('@');
    let mut out = String::with_capacity(trimmed.len());
    for c in trimmed.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    let capped: String = out.chars().take(64).collect();
    if capped.is_empty() {
        "plugin".into()
    } else {
        capped
    }
}

/// Scan `RUMU_HOME/plugins/` for single-file plugins (`.js`, `.mjs`, `.cjs`,
/// `.py`), ignoring dotfiles and `*.web.js` / `*.web.mjs` web entries.
pub fn discover_files(home: &Path) -> Vec<DiscoveredFile> {
    let dir = home.join(PLUGINS_DIR);
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut candidates: Vec<(String, u8, PathBuf, &'static str)> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.starts_with('.') || fname.ends_with(".web.js") || fname.ends_with(".web.mjs") {
            continue;
        }
        let Some((stem, ext)) = fname.rsplit_once('.') else {
            continue;
        };
        if !valid_plugin_name(stem) {
            continue;
        }
        let (prio, prog) = match ext {
            "js" => (0u8, "node"),
            "mjs" => (1, "node"),
            "cjs" => (2, "node"),
            "py" => (3, "python3"),
            _ => continue,
        };
        candidates.push((stem.to_owned(), prio, path, prog));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (name, _, path, prog) in candidates {
        if !seen.insert(name.clone()) {
            continue;
        }
        let web = [format!("{name}.web.js"), format!("{name}.web.mjs")]
            .into_iter()
            .map(|f| dir.join(f))
            .find(|p| p.is_file());
        let rel = Path::new(PLUGINS_DIR)
            .join(path.file_name().unwrap_or_default())
            .to_string_lossy()
            .into_owned();
        out.push(DiscoveredFile {
            name,
            argv: vec![prog.into(), rel],
            file: path,
            web,
        });
    }
    out
}

/// Resolve an installed npm package under `RUMU_HOME/plugins/.packages` to
/// its node command, package root, optional web entry and version.
pub fn resolve_package(home: &Path, pkg: &str) -> Result<ResolvedPackage, String> {
    let prefix = packages_dir(home);
    let link = prefix.join("node_modules").join(pkg);
    let pkg_dir = link
        .canonicalize()
        .map_err(|_| format!("package `{pkg}` is not installed"))?;
    let pkg_json_path = pkg_dir.join("package.json");
    let raw = std::fs::read_to_string(&pkg_json_path)
        .map_err(|e| format!("reading `{pkg}` package.json: {e}"))?;
    let json: Value =
        serde_json::from_str(&raw).map_err(|e| format!("parsing `{pkg}` package.json: {e}"))?;

    let version = json
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let entry_rel = backend_entry(&json, &pkg_dir).ok_or_else(|| {
        format!("package `{pkg}` has no runnable entry (`rumu.backend`, `bin`, `main`, `exports`, or `dist/index.js`)")
    })?;
    let entry = safe_inside(&pkg_dir, &entry_rel)?;
    let web = json
        .get("rumu")
        .and_then(|r| r.get("web"))
        .and_then(Value::as_str)
        .and_then(|w| safe_inside(&pkg_dir, w).ok());

    Ok(ResolvedPackage {
        argv: vec!["node".into(), entry.to_string_lossy().into_owned()],
        dir: pkg_dir,
        web,
        version,
    })
}

fn backend_entry(json: &Value, pkg_dir: &Path) -> Option<String> {
    if let Some(s) = json
        .get("rumu")
        .and_then(|r| r.get("backend"))
        .and_then(Value::as_str)
    {
        return Some(s.to_owned());
    }
    if let Some(bin) = json.get("bin") {
        if let Some(s) = bin.as_str() {
            return Some(s.to_owned());
        }
        if let Some(map) = bin.as_object()
            && let Some(s) = map.values().find_map(Value::as_str)
        {
            return Some(s.to_owned());
        }
    }
    if let Some(s) = json.get("main").and_then(Value::as_str) {
        return Some(s.to_owned());
    }
    if let Some(exp) = json.get("exports") {
        let dot = exp.get(".").unwrap_or(exp);
        if let Some(s) = dot.as_str() {
            return Some(s.to_owned());
        }
        if let Some(s) = dot
            .get("default")
            .or_else(|| dot.get("node"))
            .and_then(Value::as_str)
        {
            return Some(s.to_owned());
        }
    }
    if pkg_dir.join("dist/index.js").is_file() {
        return Some("dist/index.js".into());
    }
    None
}

fn safe_inside(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let resolved = root
        .join(rel)
        .canonicalize()
        .map_err(|_| format!("entry `{rel}` does not exist"))?;
    if !resolved.starts_with(root) {
        return Err(format!("entry `{rel}` escapes package directory"));
    }
    Ok(resolved)
}

fn pnpm_bin() -> String {
    std::env::var("RUMU_PNPM").unwrap_or_else(|_| "pnpm".into())
}

fn ensure_prefix(home: &Path) -> Result<PathBuf, String> {
    let prefix = packages_dir(home);
    std::fs::create_dir_all(&prefix).map_err(|e| format!("creating plugin packages dir: {e}"))?;
    let manifest = prefix.join("package.json");
    if !manifest.exists() {
        std::fs::write(&manifest, "{\"name\":\"rumu-plugins\",\"private\":true}\n")
            .map_err(|e| format!("initializing plugin packages manifest: {e}"))?;
    }
    Ok(prefix)
}

fn read_deps(prefix: &Path) -> BTreeMap<String, String> {
    let Ok(raw) = std::fs::read_to_string(prefix.join("package.json")) else {
        return BTreeMap::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return BTreeMap::new();
    };
    val.get("dependencies")
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

fn infer_pkg_name(spec: &str, deps: &BTreeMap<String, String>) -> Option<String> {
    let s = spec.trim();
    if deps.contains_key(s) {
        return Some(s.to_owned());
    }
    // Strip version range (`@scope/pkg@^1.0` → `@scope/pkg`, `pkg@latest` → `pkg`).
    let stripped = if let Some(rest) = s.strip_prefix('@') {
        match rest.rfind('@') {
            Some(i) => &s[..i + 1],
            None => s,
        }
    } else {
        match s.rfind('@') {
            Some(i) => &s[..i],
            None => s,
        }
    };
    if deps.contains_key(stripped) {
        return Some(stripped.to_owned());
    }
    // Match by dependency value (e.g. `file:../foo`).
    deps.iter()
        .find(|(_, v)| v.as_str() == s)
        .map(|(k, _)| k.clone())
}

async fn run_pnpm(prefix: &Path, args: &[&str]) -> Result<(), String> {
    let bin = pnpm_bin();
    let mut cmd = Command::new(&bin);
    cmd.arg("--dir")
        .arg(prefix)
        .args(args)
        .arg("--ignore-scripts")
        .arg("--config.auto-install-peers=false")
        .arg("--reporter=append-only")
        .env_remove("CI")
        .kill_on_drop(true);
    let output = tokio::time::timeout(INSTALL_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("`{bin}` timed out after {}s", INSTALL_TIMEOUT.as_secs()))?
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("`{bin}` is required to manage plugin packages (not found in PATH)")
            } else {
                format!("running `{bin}`: {e}")
            }
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("pnpm failed: {detail}"));
    }
    Ok(())
}

/// Install an npm plugin package `spec` into `RUMU_HOME/plugins/.packages`.
/// Returns `(package_name, version)`.
pub async fn install_package(home: &Path, spec: &str) -> Result<(String, Option<String>), String> {
    let spec = spec.trim();
    if spec.is_empty() || spec.starts_with('-') {
        return Err("invalid package spec".into());
    }
    let _guard = INSTALL_LOCK.lock().await;
    let prefix = ensure_prefix(home)?;
    let before = read_deps(&prefix);
    run_pnpm(&prefix, &["add", spec]).await?;
    let after = read_deps(&prefix);

    let pkg = after
        .keys()
        .find(|k| !before.contains_key(*k))
        .cloned()
        .or_else(|| infer_pkg_name(spec, &after))
        .ok_or_else(|| format!("could not determine installed package name for `{spec}`"))?;

    match resolve_package(home, &pkg) {
        Ok(resolved) => Ok((pkg, resolved.version)),
        Err(err) => {
            // Roll back a package that has no runnable entry if it was newly added.
            if !before.contains_key(&pkg) {
                let _ = run_pnpm(&prefix, &["remove", &pkg]).await;
            }
            Err(err)
        }
    }
}

/// Update an installed npm plugin package in `RUMU_HOME/plugins/.packages`.
pub async fn update_package(home: &Path, pkg: &str) -> Result<Option<String>, String> {
    let _guard = INSTALL_LOCK.lock().await;
    let prefix = ensure_prefix(home)?;
    run_pnpm(&prefix, &["update", pkg]).await?;
    Ok(resolve_package(home, pkg)?.version)
}

/// Remove an installed npm plugin package from `RUMU_HOME/plugins/.packages`.
pub async fn remove_package(home: &Path, pkg: &str) -> Result<(), String> {
    let _guard = INSTALL_LOCK.lock().await;
    let prefix = packages_dir(home);
    let deps = read_deps(&prefix);
    if !deps.contains_key(pkg) {
        return Ok(());
    }
    run_pnpm(&prefix, &["remove", pkg]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_single_files_and_pairs_web_entries() {
        let dir = tempfile::tempdir().unwrap();
        let plugins = dir.path().join(PLUGINS_DIR);
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::write(plugins.join("alpha.js"), "// js").unwrap();
        std::fs::write(plugins.join("alpha.web.js"), "// web").unwrap();
        std::fs::write(plugins.join("beta.py"), "# py").unwrap();
        std::fs::write(plugins.join(".hidden.js"), "// ignored").unwrap();
        std::fs::write(plugins.join("notes.txt"), "ignored").unwrap();
        std::fs::create_dir_all(plugins.join(".packages")).unwrap();

        let found = discover_files(dir.path());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "alpha");
        assert_eq!(found[0].argv, vec!["node", "plugins/alpha.js"]);
        assert_eq!(found[0].web, Some(plugins.join("alpha.web.js")));
        assert_eq!(found[1].name, "beta");
        assert_eq!(found[1].argv, vec!["python3", "plugins/beta.py"]);
        assert_eq!(found[1].web, None);
    }

    #[test]
    fn resolves_installed_package_entries() {
        let dir = tempfile::tempdir().unwrap();
        let pkg_dir = packages_dir(dir.path()).join("node_modules/@demo/dice");
        std::fs::create_dir_all(pkg_dir.join("dist")).unwrap();
        std::fs::write(pkg_dir.join("dist/index.js"), "// backend").unwrap();
        std::fs::write(pkg_dir.join("dist/web.js"), "// web").unwrap();
        std::fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"@demo/dice","version":"1.2.3","main":"dist/index.js","rumu":{"web":"dist/web.js"}}"#,
        )
        .unwrap();

        let resolved = resolve_package(dir.path(), "@demo/dice").unwrap();
        assert_eq!(resolved.version.as_deref(), Some("1.2.3"));
        assert_eq!(resolved.argv[0], "node");
        assert!(resolved.argv[1].ends_with("dist/index.js"));
        assert!(resolved.web.unwrap().ends_with("dist/web.js"));
    }

    #[test]
    fn derives_safe_default_names() {
        assert_eq!(default_plugin_name("@rumu/plugin-dice"), "rumu-plugin-dice");
        assert_eq!(default_plugin_name("my_plugin"), "my_plugin");
    }
}
