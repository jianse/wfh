use std::env;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var_os("CARGO_FEATURE_EMBED").is_none() {
        return;
    }

    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"),
    );
    let project_root = manifest_dir
        .parent()
        .expect("the spa crate lives below the workspace root")
        .to_path_buf();
    let ui_dir = project_root.join("ui");

    // Cargo reruns this script only when one of these inputs changes (or when
    // the build is clean). The ui/dist output is deliberately not listed: this
    // script writes it and listing it would make every embed build dirty again.
    for path in [
        "src",
        "build",
        "index.html",
        "package.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        "vite.config.ts",
        "tsconfig.json",
        "tsconfig.app.json",
        "tsconfig.node.json",
        "env.d.ts",
        ".env",
        ".env.production",
        ".env.local",
        ".env.production.local",
        "public/favicon.ico",
        "public/favicon-old.ico",
    ] {
        let path = ui_dir.join(path);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    eprintln!("[embed] building the frontend");
    install_pnpm_dependencies(&ui_dir);
    run_pnpm(&ui_dir, &["run", "build"]);

    // `data` and `locale` are runtime-generated site files. Vite copies
    // anything under ui/public into ui/dist, so remove those directories before
    // rust-embed packs ui/dist. They stay outside the binary; the service
    // downloads/publishes them at runtime into the configured site root.
    let dist = ui_dir.join("dist");
    for generated in ["data", "locale"] {
        remove_dir_if_exists(&dist.join(generated)).unwrap_or_else(|err| {
            panic!(
                "failed to exclude {} from the embedded UI: {err}",
                dist.join(generated).display()
            )
        });
    }

    validate_dist(&dist)
        .unwrap_or_else(|err| panic!("the frontend build did not produce a usable UI: {err}"));

    eprintln!("[embed] frontend build complete; Cargo can now embed ui/dist");
}

fn install_pnpm_dependencies(ui_dir: &Path) {
    // Keep node_modules in sync after package.json/lockfile changes. pnpm makes
    // an already up-to-date install cheap.
    eprintln!("[embed] installing frontend dependencies with pnpm");
    run_pnpm(ui_dir, &["install", "--frozen-lockfile"]);
}

fn run_pnpm(ui_dir: &Path, args: &[&str]) {
    let mut command = pnpm_command(ui_dir);
    command.args(args);

    eprintln!("[embed] pnpm {} (in {})", args.join(" "), ui_dir.display());
    let status = command.status().unwrap_or_else(|err| {
        panic!(
            "failed to run pnpm: {err}\n\
             Building with the `embed` feature needs Node.js and pnpm on PATH."
        )
    });
    if !status.success() {
        panic!("`pnpm {}` failed with {status}", args.join(" "));
    }
}

#[cfg(windows)]
fn pnpm_command(ui_dir: &Path) -> Command {
    // pnpm is a .cmd shim on Windows, which CreateProcess cannot run directly.
    let mut command = Command::new("cmd");
    command
        .arg("/D")
        .arg("/C")
        .arg("pnpm.cmd")
        .current_dir(ui_dir);
    command
}

#[cfg(not(windows))]
fn pnpm_command(ui_dir: &Path) -> Command {
    let mut command = Command::new("pnpm");
    command.current_dir(ui_dir);
    command
}

fn remove_dir_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn validate_dist(dist: &Path) -> Result<(), String> {
    let index_path = dist.join("index.html");
    let metadata = std::fs::metadata(&index_path)
        .map_err(|err| format!("{} is missing ({err})", index_path.display()))?;
    if metadata.len() == 0 {
        return Err(format!("{} is empty", index_path.display()));
    }

    let assets_dir = dist.join("assets");
    if !assets_dir.is_dir() {
        return Err(format!("{} is missing", assets_dir.display()));
    }

    for generated in ["data", "locale"] {
        let path = dist.join(generated);
        if path.exists() {
            return Err(format!(
                "{} still exists after the frontend build",
                path.display()
            ));
        }
    }

    Ok(())
}
