//! El proceso del conversor: cómo se lanza, se escucha y se para.

use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::system::{self, Places};

/// Medido por ACECM: lo que pide el conversor antes de repartir trabajo y por cada hilo.
const BASE: u64 = 900 << 20;
const PER_THREAD: u64 = 700 << 20;
/// Lo que se deja libre para lo demás.
const MARGIN: u64 = 2 << 30;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// El freno de la conversión en curso.
#[derive(Default)]
pub struct Control {
    stop: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Control {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(child) = lock(&self.child).as_mut() {
            let _ = child.kill();
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

#[derive(Clone)]
pub struct Runner {
    /// El .exe que hace de conversor: este mismo, salvo en las pruebas.
    pub exe: PathBuf,
    pub places: Places,
}

pub fn threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let wanted = (cores / 2).max(1);
    let Some(free) = system::memory_free() else { return wanted };
    wanted.min((free.saturating_sub(MARGIN + BASE) / PER_THREAD).max(1) as usize)
}

/// Cada línea, aunque traiga bytes que no son UTF-8: cortar ahí cerraría la tubería y mataría al conversor.
fn each_line(from: impl Read, mut on: impl FnMut(String)) {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    while matches!(from.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        on(String::from_utf8_lossy(&line).trim_end().to_owned());
        line.clear();
    }
}

impl Runner {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.exe);
        command.args(args).env(crate::cli::CHILD, "1");
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(content) = &self.places.content {
            command.env("ACECONV_GAME_CONTENT", content);
        }
        let shared = self.places.work.join("_aceconv");
        command.env("ACECONV_DONOR_DIR", shared.join("donor")).env("ACECONV_FMOD_DIR", shared.join("fmod_template"));
        let threads = threads().to_string();
        command.env("ACECONV_THREADS", &threads).env("ACECONV_SHARE_THREADS", &threads);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        command
    }

    /// Una consulta corta. Devuelve su código y lo que dijo.
    pub fn ask(&self, args: &[&str]) -> io::Result<(i32, String, String)> {
        let child = self.command(args).spawn()?;
        system::tie_to_us(&child);
        let out = child.wait_with_output()?;
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        Ok((out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr)))
    }

    /// Una orden larga: `on(es_error, línea)` la oye mientras corre y `control` la para.
    pub fn run(&self, args: &[&str], cwd: &Path, control: &Control, on: &(dyn Fn(bool, String) + Sync)) -> io::Result<i32> {
        let mut child = self.command(args).current_dir(cwd).spawn()?;
        system::tie_to_us(&child);
        let (out, err) = (child.stdout.take(), child.stderr.take());
        *lock(&control.child) = Some(child);
        // Puede que pidieran parar antes de que hubiera un proceso que parar.
        if control.stopped() {
            control.stop();
        }
        std::thread::scope(|s| {
            s.spawn(|| err.map(|e| each_line(e, |l| on(true, l))));
            if let Some(out) = out {
                each_line(out, |l| on(false, l));
            }
        });
        loop {
            // El candado se suelta entre intentos para que `stop` pueda entrar.
            let status = lock(&control.child).as_mut().map(Child::try_wait);
            match status {
                Some(Ok(None)) => std::thread::sleep(Duration::from_millis(20)),
                other => {
                    *lock(&control.child) = None;
                    return other.unwrap_or(Ok(None)).map(|s| s.and_then(|s| s.code()).unwrap_or(-1));
                }
            }
        }
    }
}
