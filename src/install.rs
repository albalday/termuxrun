use crate::env;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const PLUGIN: &str = ".gemini/config/plugins/termuxrun";
const EXPORT: &str = r#"export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH""#;

fn config() -> io::Result<Value> {
    let exe = env::executable()?;
    let mut config: Value = serde_json::from_str(include_str!("../assets/agy/mcp_config.json.in"))?;
    let server = &mut config["mcpServers"]["termuxrun"];
    if let Some(ld) = env::loader(&exe) {
        server["command"] = json!(ld);
        server["args"] = json!([exe, "mcp"]);
    } else {
        server["command"] = json!(exe);
    }
    Ok(config)
}
fn atomic(path: &Path, data: &str) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = f
        .write_all(data.as_bytes())
        .and_then(|_| f.sync_all())
        .and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn has_local(home: &Path) -> bool {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|p| p == home.join(".local/bin"))
}
fn bashrc(home: &Path) -> io::Result<()> {
    let path = home.join(".bashrc");
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let covered = |dir: &str| {
        text.lines()
            .filter(|l| {
                l.trim_start().starts_with("export PATH=") || l.trim_start().starts_with("PATH=")
            })
            .any(|l| {
                ["$HOME", "${HOME}", "~", &home.to_string_lossy()]
                    .iter()
                    .any(|h| l.contains(&format!("{h}/{dir}/bin")))
            })
    };
    if !(covered(".local") && covered(".cargo")) {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)?;
        if !text.is_empty() && !text.ends_with('\n') {
            writeln!(f)?;
        }
        writeln!(f, "{EXPORT}")?;
    }
    Ok(())
}
pub fn install(mut args: &[&str]) -> io::Result<()> {
    let (mut target, mut rc, mut force) = ("agy", false, false);
    while !args.is_empty() {
        match args {
            ["--target", t @ ("agy" | "json"), rest @ ..] => {
                target = t;
                args = rest;
            }
            ["--bashrc", rest @ ..] => {
                rc = true;
                args = rest;
            }
            ["--force", rest @ ..] => {
                force = true;
                args = rest;
            }
            _ => return Err(io::Error::other("Invalid install options")),
        }
    }
    let config = serde_json::to_string_pretty(&config()?)?;
    if target == "json" {
        println!("{config}");
        return Ok(());
    }
    let home = env::home()?;
    let root = home.join(PLUGIN);
    if root.is_symlink() || root.join("rules").is_symlink() {
        return Err(io::Error::other("Plugin directory is a symlink"));
    }
    let files = [
        ("plugin.json", include_str!("../assets/agy/plugin.json")),
        ("mcp_config.json", config.as_str()),
        (
            "rules/AGENTS.md",
            include_str!("../assets/agy/rules/AGENTS.md"),
        ),
    ];
    if !force
        && root.exists()
        && fs::read_to_string(root.join("plugin.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .is_none_or(|v| v["name"] != "termuxrun")
    {
        return Err(io::Error::other(
            "Unknown or incomplete plugin directory. Inspect it before using --force",
        ));
    }
    fs::create_dir_all(root.join("rules"))?;
    for (name, data) in files {
        atomic(&root.join(name), data)?;
    }
    if rc {
        bashrc(&home)?;
    } else if !has_local(&home)
        || !std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .any(|d| d.join("termuxrun").is_file())
    {
        eprintln!("Run `termuxrun install --bashrc` to update PATH.");
    }
    println!("Plugin installed in {}", root.display());
    Ok(())
}
pub fn uninstall() -> io::Result<()> {
    let dir = env::home()?.join(PLUGIN);
    if !dir.exists() {
        return Ok(());
    }
    if dir.is_symlink()
        || serde_json::from_str::<Value>(&fs::read_to_string(dir.join("plugin.json"))?)?["name"]
            != "termuxrun"
    {
        return Err(io::Error::other("Unrecognized plugin directory"));
    }
    fs::remove_dir_all(dir)
}
pub fn doctor() -> io::Result<()> {
    let home = env::home()?;
    let p = env::prefix();
    let v = env::build_child_env(env::Vars::new(), true);
    let sh = env::shell(&v)?;
    let ld = env::linker();
    let lib = p.as_ref().map(|p| format!("{p}/lib/libtermux-exec.so"));
    let preload = lib.as_ref().is_some_and(|s| Path::new(s).is_file());
    println!(
        "Termux={} PREFIX={p:?} {}-bit\nLinker={ld:?}\nlibtermux-exec={lib:?} present={preload}\nShell={} ELF={}\nPlugin={} ~/.local/bin in PATH={}",
        p.is_some(),
        usize::BITS,
        sh.display(),
        env::elf(&sh),
        home.join(PLUGIN).join("plugin.json").exists(),
        has_local(&home)
    );
    let tmp = v
        .get("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = tmp.join(format!("termuxrun-doctor-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open(&path)?;
    let result = (|| -> io::Result<_> {
        file.write_all(b"#!/usr/bin/env sh\necho script-ok\n")?;
        drop(file);
        env::command(
            r#"echo ok && "$1""#,
            &[std::ffi::OsStr::new("doctor"), path.as_os_str()],
            v,
            false,
        )?
        .output()
    })();
    let _ = fs::remove_file(path);
    let out = result?;
    print!("{}", String::from_utf8_lossy(&out.stdout));
    if !out.status.success()
        || out.stdout != b"ok\nscript-ok\n"
        || (p.is_some() && (!env::elf(&sh) || ld.is_none() || !preload))
    {
        return Err(io::Error::other(format!(
            "Doctor check failed. {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(())
}
