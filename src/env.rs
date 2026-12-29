use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Read},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
pub type Vars = BTreeMap<String, String>;
pub fn disabled() -> bool {
    ["AGY_ZEROCHAT_ACP", "TERMUXRUN_DISABLED"]
        .iter()
        .any(|k| env::var(k).as_deref() == Ok("1"))
}
pub fn elf(p: &Path) -> bool {
    let mut magic = [0; 4];
    fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == *b"\x7fELF"
}
pub fn linker() -> Option<PathBuf> {
    let paths: &[&str] = if cfg!(target_pointer_width = "64") {
        &[
            "/system/bin/linker64",
            "/apex/com.android.runtime/bin/linker64",
        ]
    } else {
        &["/system/bin/linker"]
    };
    paths.iter().map(PathBuf::from).find(|p| p.is_file())
}
pub fn loader(p: &Path) -> Option<PathBuf> {
    let real = p.canonicalize().ok()?;
    if real.starts_with("/data") && elf(&real) {
        linker()
    } else {
        None
    }
}
pub fn prefix() -> Option<String> {
    let p = env::var("PREFIX")
        .ok()
        .filter(|s| Path::new(s).is_dir())
        .unwrap_or_else(|| "/data/data/com.termux/files/usr".into());
    (env::var_os("TERMUX_VERSION").is_some()
        || (Path::new(&p).is_dir()
            && (p.starts_with("/data/data/com.termux/") || p.starts_with("/data/user/"))))
    .then_some(p)
}
fn normalize(v: &mut Vars, prefix: Option<&str>) {
    for k in ["AGY_ZEROCHAT_ACP", "TERMUXRUN_DISABLED"] {
        v.remove(k);
    }
    v.entry("PYTHONUNBUFFERED".into())
        .or_insert_with(|| "1".into());
    let mut path: Vec<String> = v
        .get("PATH")
        .into_iter()
        .flat_map(|s| s.split(':'))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if let Some(p) = prefix {
        v.insert("PREFIX".into(), p.into());
        if !v.get("HOME").is_some_and(|s| Path::new(s).is_dir()) {
            let fallback = Path::new(p)
                .parent()
                .map(|files| files.join("home"))
                .and_then(|h| h.into_os_string().into_string().ok())
                .unwrap_or_else(|| "/data/data/com.termux/files/home".into());
            v.insert("HOME".into(), fallback);
        }
        if !v.get("TMPDIR").is_some_and(|s| {
            Path::new(s).is_dir()
                && std::ffi::CString::new(s.as_bytes()).is_ok_and(|s| unsafe {
                    libc::access(s.as_ptr(), libc::W_OK | libc::X_OK) == 0
                })
        }) {
            v.insert("TMPDIR".into(), format!("{p}/tmp"));
        }
        let lib = format!("{p}/lib");
        let preload = format!("{lib}/libtermux-exec.so");
        if Path::new(&preload).is_file() {
            let old = v.entry("LD_PRELOAD".into()).or_default();
            if !old.split([' ', ':']).any(|s| s == preload) {
                *old = format!("{preload} {old}").trim_end().into();
            }
        }
        let mut libs = vec![lib.clone()];
        if let Some(old) = v.get("LD_LIBRARY_PATH") {
            libs.extend(
                old.split(':')
                    .filter(|s| !s.is_empty() && !s.contains("/glibc") && *s != lib)
                    .map(str::to_owned),
            );
        }
        v.insert("LD_LIBRARY_PATH".into(), libs.join(":"));
        let bin = format!("{p}/bin");
        if !path.contains(&bin) {
            path.insert(0, bin);
        }
    }
    if let Some(home) = v.get("HOME") {
        for dir in [".local/bin", ".cargo/bin"] {
            let bin = format!("{home}/{dir}");
            if Path::new(&bin).is_dir() && !path.contains(&bin) {
                path.push(bin);
            }
        }
    }
    v.insert("PATH".into(), path.join(":"));
}
pub fn build_child_env(extra: Vars, smoke: bool) -> Vars {
    let mut v: Vars = env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    if smoke {
        v.remove("LD_PRELOAD");
    }
    v.extend(extra);
    normalize(&mut v, prefix().as_deref());
    v
}
pub fn home() -> io::Result<PathBuf> {
    build_child_env(Vars::new(), false)
        .get("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("HOME inválido"))
}
pub fn cwd(s: &str) -> io::Result<PathBuf> {
    let p = if let Some(rest) = s.strip_prefix("~/") {
        home()?.join(rest)
    } else {
        PathBuf::from(s)
    };
    if !p.is_dir() {
        return Err(io::Error::other(format!("cwd inválido: {s}")));
    }
    p.canonicalize()
}
fn resolve(exe: PathBuf, arg: &Path) -> io::Result<PathBuf> {
    if !exe
        .file_name()
        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"linker"))
    {
        return Ok(exe);
    }
    let mut paths = vec![];
    if arg.as_os_str().as_encoded_bytes().contains(&b'/') {
        paths.push(arg.to_owned());
    } else {
        paths.extend(
            env::split_paths(&env::var_os("PATH").unwrap_or_default()).map(|d| d.join(arg)),
        );
        if let Some(p) = prefix() {
            paths.push(Path::new(&p).join("bin").join(arg));
        }
        for dir in [".cargo/bin", ".local/bin"] {
            paths.push(home()?.join(dir).join(arg));
        }
    }
    paths
        .into_iter()
        .find(|p| p.is_file() && elf(p))
        .ok_or_else(|| io::Error::other("No se encuentra termuxrun"))?
        .canonicalize()
}
pub fn executable() -> io::Result<PathBuf> {
    resolve(
        env::current_exe()?,
        Path::new(&env::args_os().next().unwrap_or_default()),
    )
}
pub fn shell(v: &Vars) -> io::Result<PathBuf> {
    let mut paths = Vec::new();
    for name in ["bash", "sh"] {
        if let Some(p) = prefix() {
            paths.push(Path::new(&p).join("bin").join(name));
        }
        paths.extend(env::split_paths(&v["PATH"]).map(|d| d.join(name)));
    }
    paths.extend([PathBuf::from("/system/bin/sh"), PathBuf::from("/bin/sh")]);
    paths
        .into_iter()
        .find(|p| {
            p.metadata().is_ok_and(|m| {
                m.is_file()
                    && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0
            })
        })
        .ok_or_else(|| io::Error::other("Falta bash o sh"))
}
pub fn command(line: &str, v: Vars) -> io::Result<Command> {
    let sh = shell(&v)?;
    let mut c = if let Some(ld) = loader(&sh) {
        let mut c = Command::new(ld);
        c.arg(sh);
        c
    } else {
        Command::new(sh)
    };
    c.env_clear()
        .envs(v)
        .arg("-c")
        .arg(line)
        .stdin(Stdio::null());
    Ok(c)
}
pub fn exec(dir: &str, args: &[&str]) -> io::Result<u8> {
    if args.is_empty() {
        return Err(io::Error::other("Falta el comando"));
    }
    let mut c = command(
        if args.len() == 1 { args[0] } else { r#""$@""# },
        build_child_env(Vars::new(), false),
    )?;
    if args.len() > 1 {
        c.arg("termuxrun").args(args);
    }
    let status = c.current_dir(cwd(dir)?).status()?;
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) as u8)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simulated_termux() {
        let tmp = env::temp_dir().join(format!("tr-env-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        let usr = tmp.join("usr");
        let home = tmp.join("home");
        for d in [usr.join("lib"), home.join(".local/bin")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(usr.join("lib/libtermux-exec.so"), b"").unwrap();
        let p = usr.to_str().unwrap();
        let h = home.to_str().unwrap();
        let mut v = Vars::from([
            ("PATH".into(), "".into()),
            ("LD_LIBRARY_PATH".into(), "/bad/glibc/lib:/ok".into()),
        ]);
        normalize(&mut v, Some(p));
        assert_eq!(v["HOME"], h);
        assert_eq!(v["LD_LIBRARY_PATH"], format!("{p}/lib:/ok"));
        assert_eq!(v["LD_PRELOAD"], format!("{p}/lib/libtermux-exec.so"));
        assert_eq!(v["PATH"], format!("{p}/bin:{h}/.local/bin"));
        let exe = env::current_exe().unwrap();
        assert_eq!(resolve("/system/bin/linker64".into(), &exe).unwrap(), exe);
        fs::remove_dir_all(tmp).unwrap();
    }
}
