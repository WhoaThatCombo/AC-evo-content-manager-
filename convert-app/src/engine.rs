//! La cola: convierte un coche detrás de otro en su propio hilo. Uno que falla no detiene a los demás.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::install::{self, now, room};
use crate::runner::{Control, Runner, lock};
use crate::store::{self, History, Past};
use crate::system::{self, Places};

/// Lo que un coche puede llegar a ocupar mientras se convierte.
const NEEDED: u64 = 1 << 30;
/// Cada cuánto se mira si ya cerraron el juego.
const LOOK: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    /// La primera vez: el coche base y la plantilla de sonido salen del juego de cada uno.
    Preparing,
    Converting,
    Checking,
    Installing,
    /// Convertido, a la espera de que se cierre el juego para instalarlo.
    Built,
    Done,
    Failed,
    Stopped,
}

impl State {
    pub fn running(self) -> bool {
        matches!(self, Self::Preparing | Self::Converting | Self::Checking | Self::Installing)
    }

    pub fn ended(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Stopped)
    }
}

/// Lo que se pide convertir.
#[derive(Debug, Clone)]
pub struct Want {
    pub folder: String,
    pub name: String,
    pub dir: PathBuf,
    pub id: String,
}

#[derive(Clone)]
pub struct Item {
    pub n: u64,
    pub want: Want,
    pub state: State,
    pub started: Option<Instant>,
    pub secs: f64,
    /// Lo que se estima que tarda, en segundos.
    pub guess: f64,
    pub error: String,
    pub warnings: Vec<String>,
    /// Triángulos del interior. `Some(0)`: salió sin él.
    pub interior: Option<u64>,
    pub log: Arc<Mutex<Vec<String>>>,
}

#[derive(Default)]
struct Queue {
    items: Vec<Item>,
    next: u64,
    /// El freno del que se está convirtiendo.
    current: Option<(u64, Arc<Control>)>,
    history: History,
    runner: Option<Runner>,
    upscale: bool,
    /// Sube con cada coche que entra al juego, para releer la lista.
    changes: u64,
    closing: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    news: Condvar,
    data: PathBuf,
    wake: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub items: Vec<Item>,
    pub changes: u64,
}

pub struct Engine {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    pub fn spawn(data: &Path, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let queue = Queue { next: 1, history: store::history(data), ..Queue::default() };
        let shared =
            Arc::new(Shared { queue: Mutex::new(queue), news: Condvar::new(), data: data.to_owned(), wake: Box::new(wake) });
        let own = shared.clone();
        Self { shared, thread: Some(std::thread::spawn(move || work(&own))) }
    }

    /// Dónde están las cosas. Vale para el siguiente coche, no para el que ya está en marcha.
    pub fn configure(&self, runner: Runner, upscale: bool) {
        let mut queue = lock(&self.shared.queue);
        queue.runner = Some(runner);
        queue.upscale = upscale;
    }

    pub fn snapshot(&self) -> Snapshot {
        let queue = lock(&self.shared.queue);
        Snapshot { items: queue.items.clone(), changes: queue.changes }
    }

    pub fn past(&self, folder: &str) -> Option<Past> {
        lock(&self.shared.queue).history.get(folder).cloned()
    }

    /// Pone coches al final. Devuelve cuántos entraron: los que ya estaban no se repiten.
    pub fn add(&self, wanted: Vec<Want>) -> usize {
        let mut queue = lock(&self.shared.queue);
        let mut added = 0;
        for want in wanted {
            if queue.items.iter().any(|i| !i.state.ended() && (i.want.folder == want.folder || i.want.id == want.id)) {
                continue;
            }
            queue.items.retain(|i| i.want.folder != want.folder);
            let guess = queue.guess(&want.folder);
            let n = queue.next;
            queue.next += 1;
            queue.items.push(Item {
                n,
                want,
                state: State::Waiting,
                started: None,
                secs: 0.0,
                guess,
                error: String::new(),
                warnings: Vec::new(),
                interior: None,
                log: Arc::default(),
            });
            added += 1;
        }
        self.shared.news.notify_all();
        added
    }

    pub fn retry(&self, n: u64) {
        let want = lock(&self.shared.queue).items.iter().find(|i| i.n == n && i.state.ended()).map(|i| i.want.clone());
        self.add(want.into_iter().collect());
    }

    /// Quita uno de la lista. Si está en marcha, lo para.
    pub fn remove(&self, n: u64) {
        let mut queue = lock(&self.shared.queue);
        match &queue.current {
            Some((running, control)) if *running == n => control.stop(),
            _ => {
                if let (Some(item), Some(runner)) =
                    (queue.items.iter().find(|i| i.n == n && i.state == State::Built), &queue.runner)
                {
                    discard(&runner.places.work, &item.want.id);
                }
                queue.items.retain(|i| i.n != n);
            }
        }
    }

    pub fn clear(&self) {
        lock(&self.shared.queue).items.retain(|i| !i.state.ended());
    }

    pub fn stop_all(&self) {
        let mut queue = lock(&self.shared.queue);
        queue.items.retain(|i| i.state != State::Waiting);
        if let Some((_, control)) = &queue.current {
            control.stop();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop_all();
        lock(&self.shared.queue).closing = true;
        self.shared.news.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Queue {
    fn guess(&self, folder: &str) -> f64 {
        let good = |p: &&Past| p.ok && p.secs > 0.0;
        if let Some(past) = self.history.get(folder).filter(good) {
            return past.secs;
        }
        let all: Vec<f64> = self.history.values().filter(good).map(|p| p.secs).collect();
        if all.is_empty() { 90.0 } else { all.iter().sum::<f64>() / all.len() as f64 }
    }
}

impl Shared {
    fn edit(&self, n: u64, change: impl FnOnce(&mut Item)) {
        if let Some(item) = lock(&self.queue).items.iter_mut().find(|i| i.n == n) {
            change(item);
        }
        (self.wake)();
    }
}

enum Task {
    Convert(Box<Item>, bool),
    /// Uno ya convertido, ahora que el juego está cerrado.
    Install(Box<Item>),
}

fn work(shared: &Shared) {
    while let Some((task, runner, control)) = next(shared) {
        let (Task::Convert(item, _) | Task::Install(item)) = &task;
        let n = item.n;
        // Un fallo nuestro no debe dejar la cola parada para siempre.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &task {
            Task::Convert(item, upscale) => convert(shared, &runner, item, *upscale, &control),
            Task::Install(item) => put(shared, &runner, item),
        }))
        .unwrap_or_else(|_| Err("Fallo inesperado de la app".into()));
        finish(shared, n, result, control.stopped());
    }
}

fn next(shared: &Shared) -> Option<(Task, Runner, Arc<Control>)> {
    let mut queue = lock(&shared.queue);
    loop {
        if queue.closing {
            return None;
        }
        if let Some(runner) = queue.runner.clone() {
            let built = queue.items.iter().find(|i| i.state == State::Built).cloned();
            let task = match built.filter(|_| !system::game_running()) {
                Some(item) => Some(Task::Install(Box::new(item))),
                None => {
                    let upscale = queue.upscale;
                    queue.items.iter().find(|i| i.state == State::Waiting).cloned().map(|i| Task::Convert(Box::new(i), upscale))
                }
            };
            if let Some(task) = task {
                let (Task::Convert(item, _) | Task::Install(item)) = &task;
                let control = Arc::new(Control::default());
                queue.current = Some((item.n, control.clone()));
                let state = if matches!(task, Task::Install(_)) { State::Installing } else { State::Converting };
                if let Some(i) = queue.items.iter_mut().find(|i| i.n == item.n) {
                    i.state = state;
                    i.started = Some(Instant::now());
                }
                drop(queue);
                (shared.wake)();
                return Some((task, runner, control));
            }
        }
        // Con uno a la espera del juego hay que volver a mirar; sin él, basta con que avisen.
        let waiting = queue.items.iter().any(|i| i.state == State::Built);
        let limit = if waiting { LOOK } else { Duration::from_secs(3600) };
        queue = shared.news.wait_timeout(queue, limit).unwrap_or_else(|e| e.into_inner()).0;
    }
}

fn finish(shared: &Shared, n: u64, result: Result<State, String>, stopped: bool) {
    let mut queue = lock(&shared.queue);
    queue.current = None;
    let Some(item) = queue.items.iter_mut().find(|i| i.n == n) else { return };
    match result {
        Ok(state) => item.state = state,
        Err(_) if stopped => item.state = State::Stopped,
        Err(e) => {
            item.state = State::Failed;
            item.error = e;
        }
    }
    let item = item.clone();
    if matches!(item.state, State::Done | State::Failed) {
        let past = Past { id: item.want.id, at: now(), ok: item.state == State::Done, secs: item.secs, interior: item.interior };
        queue.history.insert(item.want.folder, past);
        let _ = store::save_history(&shared.data, &queue.history);
        queue.changes += 1;
    }
    drop(queue);
    (shared.wake)();
}

/// Paquetes a medias de una conversión parada, y los donantes que no llegó a terminar.
fn sweep(work: &Path) {
    let list = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for path in list(work).into_iter().filter(|p| name(p).ends_with(".kspkg.part")) {
        let _ = fs::remove_file(path);
    }
    for path in list(&work.join("_aceconv")) {
        if ["donor.tmp-", "fmod_template.tmp-"].iter().any(|t| name(&path).starts_with(t)) {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// Borra de la carpeta de trabajo un coche que no va a llegar al juego.
fn discard(work: &Path, id: &str) {
    for ext in ["kspkg", "json"] {
        let _ = fs::remove_file(work.join(format!("{id}.{ext}")));
    }
}

/// El motivo que dio el conversor.
pub fn why(code: i32, lines: &[String]) -> String {
    if let Some(e) = lines.iter().rev().find_map(|l| l.strip_prefix("! error: ")) {
        return e.to_owned();
    }
    let panic = lines.iter().position(|l| l.starts_with("! ") && l.contains("panicked at"));
    match panic.and_then(|i| lines.get(i + 1)) {
        Some(message) => format!("El conversor se cayó: {}", message.trim_start_matches("! ")),
        None => format!("El conversor terminó con el código {code}"),
    }
}

/// Triángulos del interior, según las notas del conversor.
pub fn interior(lines: &[String]) -> Option<u64> {
    if lines.iter().any(|l| l.contains("placeholder interior")) {
        return Some(0);
    }
    let note = lines.iter().find(|l| l.contains("geometry: exterior ") && l.contains(", interior "))?;
    note.split(", interior ").nth(1)?.split(' ').next()?.parse().ok()
}

fn convert(shared: &Shared, runner: &Runner, item: &Item, upscale: bool, control: &Control) -> Result<State, String> {
    let Places { content, work, .. } = &runner.places;
    let content = content.as_ref().ok_or("No encuentro el content.kspkg de Assetto Corsa EVO. Elige su carpeta en Ajustes")?;
    if !item.want.dir.is_dir() {
        return Err(format!("Ya no existe {}", item.want.dir.display()));
    }
    fs::create_dir_all(work).map_err(|e| format!("No pude crear {}: {e}", work.display()))?;
    room(work, NEEDED)?;
    sweep(work);
    let start = Instant::now();
    let n = item.n;
    let hear = |error: bool, line: String| {
        if line.contains("building the donor car") || line.contains("building the FMOD template") {
            shared.edit(n, |i| i.state = State::Preparing);
        }
        lock(&item.log).push(if error { format!("! {line}") } else { line });
    };
    let id = item.want.id.as_str();
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let (source, out, game) = (text(&item.want.dir), text(work), text(content));
    let args = ["car", &source, &out, "--id", id, "--content", &game, "--upscale", if upscale { "on" } else { "off" }];
    let code = runner.run(&args, work, control, &hear);
    let secs = start.elapsed().as_secs_f64();
    let fail = |error: String| {
        sweep(work);
        discard(work, id);
        Err(error)
    };
    let code = match code {
        _ if control.stopped() => return fail(String::new()),
        Ok(code) => code,
        Err(e) => return fail(format!("No pude abrir el conversor: {e}")),
    };
    let package = work.join(format!("{id}.kspkg"));
    if code != 0 || !package.is_file() {
        let reason = why(code, &lock(&item.log));
        return fail(reason);
    }
    let inside = interior(&lock(&item.log));
    shared.edit(n, |i| {
        i.state = State::Checking;
        i.secs = secs;
        i.interior = inside;
    });
    if inside == Some(0) {
        // El conversor no dice qué se dejó: se mira en el modelo.
        if let Ok((0, report, _)) = runner.ask(&["interior", &source]) {
            lock(&item.log).extend(report.lines().map(|l| format!("  {l}")));
        }
    }
    let code = runner.run(&["check-car", &text(&package), &game], work, control, &hear);
    if control.stopped() {
        return fail(String::new());
    }
    if !matches!(code, Ok(0)) {
        return fail("El coche convertido no pasó la comprobación, así que no lo instalé".into());
    }
    if system::game_running() {
        return Ok(State::Built);
    }
    shared.edit(n, |i| i.state = State::Installing);
    put(shared, runner, item)
}

fn put(shared: &Shared, runner: &Runner, item: &Item) -> Result<State, String> {
    let warnings = install::install(runner, &item.want.id)?;
    shared.edit(item.n, |i| i.warnings = warnings);
    Ok(State::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn the_interior_is_read_from_the_notes() {
        let good = "note: geometry: exterior 90 tris (LODs 1/2/3/4), interior 1234 tris (LODs 1/2/3/4)";
        assert_eq!(interior(&lines(good)), Some(1234));
        let none = format!("note: geometry: no interior parts - placeholder interior\n{good}");
        assert_eq!(interior(&lines(&none)), Some(0));
        assert_eq!(interior(&lines("note: otra cosa")), None);
    }

    #[test]
    fn a_failure_says_why() {
        assert_eq!(why(1, &lines("! error: sin modelo")), "sin modelo");
        assert_eq!(why(101, &lines("! thread 'main' panicked at x.rs:1:\n! roto")), "El conversor se cayó: roto");
        assert_eq!(why(3, &[]), "El conversor terminó con el código 3");
    }
}
