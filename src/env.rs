use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs,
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
    for k in [
        "AGY_ZEROCHAT_ACP",
        "TERMUXRUN_DISABLED",
        "TERMUX_EXEC_OPTOUT",
        "TERMUX_EXEC__PROC_SELF_EXE",
    ] {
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
                *old = if old.is_empty() {
                    preload
                } else {
                    format!("{preload}:{old}")
                };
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
        .ok_or_else(|| io::Error::other("Invalid HOME"))
}
pub fn cwd(s: &str) -> io::Result<PathBuf> {
    let p = if let Some(rest) = s.strip_prefix("~/") {
        home()?.join(rest)
    } else {
        PathBuf::from(s)
    };
    if !p.is_dir() {
        return Err(io::Error::other(format!("Invalid cwd: {s}")));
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
    if let Some(self_exe) = env::var_os("TERMUX_EXEC__PROC_SELF_EXE") {
        paths.push(PathBuf::from(self_exe));
    }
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
        .ok_or_else(|| io::Error::other("Could not locate termuxrun executable"))?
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
        .ok_or_else(|| io::Error::other("bash or sh not found"))
}
#[cfg(any(target_os = "linux", target_os = "android"))]
fn raw_exec_command(
    prog: &Path,
    args: &[&OsStr],
    v: &Vars,
    new_session: bool,
) -> io::Result<Command> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;

    let prog_c = CString::new(prog.as_os_str().as_bytes())?;
    let args_c: Vec<CString> = args
        .iter()
        .map(|a| CString::new(a.as_bytes()))
        .collect::<Result<_, _>>()?;
    let env_c: Vec<CString> = v
        .iter()
        .map(|(k, val)| CString::new(format!("{k}={val}")))
        .collect::<Result<_, _>>()?;
    let mut args_ptrs = vec![0usize; args_c.len() + 1];
    let mut env_ptrs = vec![0usize; env_c.len() + 1];

    let mut c = Command::new(prog);
    c.stdin(Stdio::null());
    // Invocar SYS_execve directamente evita que libtermux-exec.so en el padre
    // intercepte /system/bin/linker64 como binario de /system y borre LD_PRELOAD.
    unsafe {
        c.pre_exec(move || {
            if new_session && libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            for (dst, src) in args_ptrs.iter_mut().zip(&args_c) {
                *dst = src.as_ptr() as usize;
            }
            args_ptrs[args_c.len()] = 0;
            for (dst, src) in env_ptrs.iter_mut().zip(&env_c) {
                *dst = src.as_ptr() as usize;
            }
            env_ptrs[env_c.len()] = 0;
            libc::syscall(
                libc::SYS_execve,
                prog_c.as_ptr(),
                args_ptrs.as_ptr().cast::<*const libc::c_char>(),
                env_ptrs.as_ptr().cast::<*const libc::c_char>(),
            );
            Err(io::Error::last_os_error())
        });
    }
    Ok(c)
}
pub fn command(
    line: &str,
    extra_args: &[&OsStr],
    mut v: Vars,
    new_session: bool,
) -> io::Result<Command> {
    use std::os::unix::process::CommandExt;

    let sh = shell(&v)?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(ld) = loader(&sh) {
        v.insert(
            "TERMUX_EXEC__PROC_SELF_EXE".into(),
            sh.to_string_lossy().into_owned(),
        );
        let mut all_args = Vec::with_capacity(4 + extra_args.len());
        all_args.extend([
            sh.as_os_str(),
            sh.as_os_str(),
            OsStr::new("-c"),
            OsStr::new(line),
        ]);
        all_args.extend_from_slice(extra_args);
        return raw_exec_command(&ld, &all_args, &v, new_session);
    }
    let mut c = Command::new(sh);
    c.env_clear()
        .envs(v)
        .arg("-c")
        .arg(line)
        .args(extra_args)
        .stdin(Stdio::null());
    if new_session {
        unsafe {
            c.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    Ok(c)
}
pub fn exec(dir: &str, args: &[&str]) -> io::Result<u8> {
    if args.is_empty() {
        return Err(io::Error::other("Missing command"));
    }
    let mut extra = Vec::new();
    let line = if args.len() == 1 {
        args[0]
    } else {
        extra.push(OsStr::new("termuxrun"));
        extra.extend(args.iter().map(OsStr::new));
        r#""$@""#
    };
    let mut c = command(line, &extra, build_child_env(Vars::new(), false), false)?;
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
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn raw_syscall_execve_preserves_env_and_errors() {
        let sh = shell(&build_child_env(Vars::new(), false)).unwrap();
        let v = Vars::from([
            ("LD_PRELOAD".into(), "".into()),
            ("CUSTOM_CHECK".into(), "intact".into()),
        ]);
        let out = raw_exec_command(
            &sh,
            &[
                sh.as_os_str(),
                OsStr::new("-c"),
                OsStr::new(r#"printf '%s:%s' "$CUSTOM_CHECK" "$1""#),
                OsStr::new("s0"),
                OsStr::new("arg1"),
            ],
            &v,
            true,
        )
        .unwrap()
        .output()
        .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"intact:arg1");

        let err = raw_exec_command(
            Path::new("/nonexistent/termuxrun-linker"),
            &[OsStr::new("linker")],
            &v,
            false,
        )
        .unwrap()
        .output()
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }
}
