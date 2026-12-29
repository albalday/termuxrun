use crate::env::{self, Vars};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::{self, Read},
    os::unix::process::{CommandExt, ExitStatusExt},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

const MAX_RUNNING_JOBS: usize = 8;
const MAX_FINISHED_JOBS: usize = 32;
const MAX_MODEL_OUTPUT_CHARS: usize = 16000;
const HEAD: usize = 2 * 1024 * 1024;
const TAIL: usize = 1024 * 1024;

#[derive(Default)]
struct Log {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: usize,
    cursor: usize,
}
impl Log {
    fn push(&mut self, b: &[u8]) {
        let n = b.len().min(HEAD - self.head.len());
        self.head.extend_from_slice(&b[..n]);
        self.tail.extend(&b[n..]);
        self.tail.drain(..self.tail.len().saturating_sub(TAIL));
        self.total += b.len();
    }
    fn read(&self, from: usize, finished: bool) -> (String, usize, bool) {
        let mut bytes = self.head.get(from..).unwrap_or_default().to_vec();
        let base = self.total - self.tail.len();
        let lost = base > from.max(self.head.len());
        let mut offset = from.saturating_sub(base);
        if lost {
            while bytes.last().is_some_and(|x| x & 192 == 128) {
                bytes.pop();
            }
            if bytes.last().is_some_and(|x| *x >= 192) {
                bytes.pop();
            }
            bytes.extend_from_slice(b"\n[... Output truncated: log buffer full ...]\n");
            while self.tail.get(offset).is_some_and(|x| x & 192 == 128) {
                offset += 1;
            }
        }
        bytes.extend(self.tail.iter().skip(offset));
        let mut end = self.total;
        if !finished {
            if let Err(e) = std::str::from_utf8(&bytes) {
                if e.error_len().is_none() {
                    end -= bytes.len() - e.valid_up_to();
                    bytes.truncate(e.valid_up_to());
                }
            }
        }
        (String::from_utf8_lossy(&bytes).into_owned(), end, lost)
    }
}

fn truncate(s: String) -> (String, bool) {
    let n = s.chars().count();
    if n <= MAX_MODEL_OUTPUT_CHARS {
        return (s, false);
    }
    let lines = s.lines().count();
    let mut a = s.split_inclusive('\n').take(60).collect::<String>();
    let mut b = s
        .split_inclusive('\n')
        .skip(lines.saturating_sub(40))
        .collect::<String>();
    if lines <= 100 || a.chars().count() + b.chars().count() > MAX_MODEL_OUTPUT_CHARS - 100 {
        let half = (MAX_MODEL_OUTPUT_CHARS - 100) / 2;
        a = s.chars().take(half).collect();
        b = s.chars().skip(n - half).collect();
    }
    let omitted = lines.saturating_sub(a.lines().count() + b.lines().count());
    (
        format!(
            "{a}\n\n[... Output truncated: omitted {omitted} lines ({n} total chars) ...]\n\n{b}"
        ),
        true,
    )
}

#[derive(Default)]
struct State {
    log: Log,
    done: Option<(i32, Duration)>,
}
struct Job {
    id: u64,
    pid: i32,
    line: String,
    dir: std::path::PathBuf,
    start: Instant,
    state: Mutex<State>,
    changed: Condvar,
}
impl Job {
    fn running(&self) -> bool {
        self.state.lock().unwrap().done.is_none()
    }
    fn signal(&self, sig: i32) {
        let state = self.state.lock().unwrap();
        if state.done.is_none() {
            unsafe {
                libc::killpg(self.pid, sig);
            }
        }
    }
    fn stop(&self, grace: Duration) {
        self.signal(libc::SIGTERM);
        let (state, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), grace, |s| s.done.is_none())
            .unwrap();
        if state.done.is_none() {
            unsafe {
                libc::killpg(self.pid, libc::SIGKILL);
            }
            drop(
                self.changed
                    .wait_timeout_while(state, Duration::from_secs(2), |s| s.done.is_none())
                    .unwrap(),
            );
        }
    }
    fn summary(&self, s: &State) -> Value {
        let elapsed = s
            .done
            .map(|d| d.1)
            .unwrap_or_else(|| self.start.elapsed())
            .as_millis();
        json!({"job_id":self.id,"command":self.line,"cwd":self.dir,"elapsed_ms":elapsed,
"status":if s.done.is_some(){"completed"}else{"running"},"exit_code":s.done.map(|d|d.0)})
    }
    fn report(&self, wait: Duration, full: bool, pattern: &str, reason: &str) -> Value {
        let patterns: Vec<_> = pattern
            .split('|')
            .filter(|p| !p.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut matched = false;
        let (mut state, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), wait, |s| {
                if s.done.is_some() {
                    return false;
                }
                if !patterns.is_empty() {
                    let text = s
                        .log
                        .read(if full { 0 } else { s.log.cursor }, false)
                        .0
                        .to_lowercase();
                    matched = patterns.iter().any(|p| text.contains(p));
                }
                !matched
            })
            .unwrap();
        let mut reply = self.summary(&state);
        let (text, end, lost) = state.log.read(
            if full { 0 } else { state.log.cursor },
            state.done.is_some(),
        );
        state.log.cursor = end;
        drop(state);
        let (out, cut) = truncate(text);
        reply["output"] = json!(out);
        reply["truncated"] = json!(lost || cut);
        if reply["status"] == "running" {
            reply["returned_because"] = json!(if matched { "pattern_matched" } else { reason });
        } else {
            reply["duration_ms"] = reply["elapsed_ms"].clone();
        }
        reply
    }
}

#[derive(Default)]
pub struct JobManager {
    jobs: VecDeque<Arc<Job>>,
    next: u64,
    closed: bool,
}
impl JobManager {
    fn start(&mut self, line: &str, dir: &str, extra: Vars) -> io::Result<Arc<Job>> {
        if self.closed {
            return Err(io::Error::other("Sesión cerrada"));
        }
        let dir = env::cwd(dir)?;
        let mut running = 0;
        for job in &self.jobs {
            if job.running() {
                running += 1;
                if job.dir == dir && job.line.trim() == line.trim() {
                    return Err(io::Error::other(format!(
                        "Ya en ejecución, consulta check_command con job_id={}",
                        job.id
                    )));
                }
            }
        }
        if running >= MAX_RUNNING_JOBS {
            return Err(io::Error::other("Límite de 8 trabajos activos"));
        }
        let mut cmd = env::command(line, env::build_child_env(extra, false))?;
        let (mut reader, writer) = io::pipe()?;
        cmd.current_dir(&dir)
            .stdout(writer.try_clone()?)
            .stderr(writer);
        // setsid es segura entre fork y exec. El grupo queda aislado del servidor.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let mut child = cmd.spawn()?;
        drop(cmd);
        self.next += 1;
        let job = Arc::new(Job {
            id: self.next,
            pid: child.id() as i32,
            line: line.into(),
            dir,
            start: Instant::now(),
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        self.jobs.push_back(job.clone());
        let j = job.clone();
        thread::spawn(move || {
            let mut buf = [0; 8192];
            // El pipe permanece abierto mientras los descendientes conserven sus descriptores.
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        j.state.lock().unwrap().log.push(&buf[..n]);
                        j.changed.notify_all();
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let code = child
                .wait()
                .map(|s| s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)))
                .unwrap_or(1);
            j.state.lock().unwrap().done = Some((code, j.start.elapsed()));
            j.changed.notify_all();
        });
        Ok(job)
    }
    fn prune(&mut self) {
        let mut n = 0;
        for i in (0..self.jobs.len()).rev() {
            if !self.jobs[i].running() {
                n += 1;
                if n > MAX_FINISHED_JOBS {
                    self.jobs.remove(i);
                }
            }
        }
    }
    pub fn close(&mut self) {
        self.closed = true;
        for j in &self.jobs {
            j.signal(libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        for j in &self.jobs {
            if j.running() {
                j.stop(deadline.saturating_duration_since(Instant::now()));
            }
        }
    }
}
pub type Manager = Arc<Mutex<JobManager>>;
fn opt<'a>(a: &'a Value, k: &str) -> Option<&'a Value> {
    a.get(k).filter(|v| !v.is_null())
}
fn seconds(a: &Value, k: &str, min: f64, default: f64) -> io::Result<Duration> {
    let n = match opt(a, k) {
        None => default,
        Some(v) => v.as_f64().unwrap_or(-1.),
    };
    if !(min..=240.).contains(&n) {
        return Err(io::Error::other(format!("{k} fuera de rango")));
    }
    Ok(Duration::from_secs_f64(n))
}
fn flag(a: &Value, k: &str) -> io::Result<bool> {
    match opt(a, k) {
        None => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| io::Error::other(format!("{k} debe ser booleano"))),
    }
}
pub fn call(manager: &Manager, name: &str, a: &Value) -> io::Result<Value> {
    manager.lock().unwrap().prune();
    match name {
        "run_command" => {
            let line = a["command"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| io::Error::other("Falta command"))?;
            let dir = a["cwd"]
                .as_str()
                .ok_or_else(|| io::Error::other("Falta cwd"))?;
            let extra: Vars = match opt(a, "env") {
                None => Vars::new(),
                Some(v) => serde_json::from_value(v.clone())?,
            };
            if extra.keys().any(|k| k.is_empty() || k.contains('=')) {
                return Err(io::Error::other("env inválido"));
            }
            let timeout = seconds(a, "timeout_seconds", 1., 30.)?;
            let bg = flag(a, "background")?;
            let j = manager.lock().unwrap().start(line, dir, extra)?;
            Ok(j.report(
                if bg { Duration::from_secs(2) } else { timeout },
                true,
                "",
                if bg {
                    "background_started"
                } else {
                    "timeout_backgrounded"
                },
            ))
        }
        "check_command" => {
            let wait = seconds(a, "wait_seconds", 0., 15.)?;
            let stop = flag(a, "stop")?;
            let full = flag(a, "full_output")?;
            let pattern = match opt(a, "pattern") {
                None => "",
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| io::Error::other("pattern debe ser texto"))?,
            };
            let guard = manager.lock().unwrap();
            let Some(id) = opt(a, "job_id") else {
                if stop {
                    return Err(io::Error::other("Falta job_id"));
                }
                return Ok(
                    json!({"jobs":guard.jobs.iter().map(|j|j.summary(&j.state.lock().unwrap())).collect::<Vec<_>>()}),
                );
            };
            let j = guard
                .jobs
                .iter()
                .find(|j| Some(j.id) == id.as_u64())
                .cloned()
                .ok_or_else(|| io::Error::other("job_id desconocido"))?;
            drop(guard);
            if stop {
                j.stop(Duration::from_secs(3));
            }
            Ok(j.report(
                if stop { Duration::ZERO } else { wait },
                full,
                pattern,
                "wait_elapsed",
            ))
        }
        _ => Err(io::Error::other("Herramienta desconocida")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits() {
        let s = "🚀ñ".repeat(8000);
        assert_eq!(truncate(s.clone()), (s.clone(), false));
        let (out, cut) = truncate(s.as_str().to_owned() + "ñ");
        assert!(cut && out.contains("16001 total chars") && !out.contains('�'));
    }
}
