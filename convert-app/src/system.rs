//! Lo que hace falta de Windows: dónde están los juegos, si EVO está abierto, memoria y disco.

use std::path::{Path, PathBuf};

/// Dónde está todo lo que usa una conversión.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// El content.kspkg de EVO, si se encontró.
    pub content: Option<PathBuf>,
    /// content\cars de Assetto Corsa, si se encontró.
    pub cars: Option<PathBuf>,
    /// Saved Games\ACE
    pub ace: PathBuf,
    /// Donde se construye antes de instalar.
    pub work: PathBuf,
}

impl Places {
    pub fn mods(&self) -> PathBuf {
        self.ace.join("mods")
    }

    pub fn find(settings: &crate::store::Settings, data: &Path) -> Self {
        let game = |own: &Path, name: &str| {
            if own.as_os_str().is_empty() { steam_game(name) } else { Some(own.to_owned()) }
        };
        let content = game(&settings.evo, "Assetto Corsa EVO").map(|d| d.join("content.kspkg")).filter(|p| p.is_file());
        let cars = game(&settings.ac, "assettocorsa").map(|d| d.join("content").join("cars")).filter(|p| p.is_dir());
        Self { content, cars, ace: saved_games().join("ACE"), work: data.join("trabajo") }
    }
}

/// Las rutas de las bibliotecas que lista libraryfolders.vdf.
pub fn libraries(vdf: &str) -> Vec<PathBuf> {
    let path = |line: &str| {
        let mut quoted = line.split('"').skip(1).step_by(2);
        (quoted.next()? == "path").then(|| quoted.next().map(|p| PathBuf::from(p.replace("\\\\", "\\"))))?
    };
    vdf.lines().filter_map(path).collect()
}

fn steam_game(name: &str) -> Option<PathBuf> {
    let steam = imp::steam()?;
    let vdf = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
    std::iter::once(steam).chain(libraries(&vdf)).map(|l| l.join("steamapps").join("common").join(name)).find(|d| d.is_dir())
}

pub use imp::{free_space, game_running, memory_free, open_folder, saved_games, tie_to_us};

pub fn data_dir() -> PathBuf {
    let base = if cfg!(windows) { std::env::var_os("LOCALAPPDATA") } else { std::env::var_os("XDG_DATA_HOME") };
    base.map_or_else(std::env::temp_dir, PathBuf::from).join("AcAEvo")
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::process::Child;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::UI::Shell::{FOLDERID_SavedGames, SHGetKnownFolderPath};
    use windows_sys::core::w;

    fn os(wide: &[u16]) -> std::ffi::OsString {
        std::ffi::OsString::from_wide(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
    }

    pub fn steam() -> Option<PathBuf> {
        let mut data = vec![0_u16; 2048];
        let mut size = (data.len() * 2) as u32;
        // SAFETY: `size` es el tamaño real del destino.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Valve\\Steam"),
                w!("SteamPath"),
                RRF_RT_REG_SZ,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (code == ERROR_SUCCESS).then(|| PathBuf::from(os(&data).to_string_lossy().replace('/', "\\")))
    }

    pub fn saved_games() -> PathBuf {
        let mut out = null_mut();
        // SAFETY: Windows reserva la cadena y la termina en cero; se libera aquí mismo.
        unsafe {
            if SHGetKnownFolderPath(&FOLDERID_SavedGames, 0, null_mut(), &mut out) == 0 && !out.is_null() {
                let len = (0..).take_while(|i| *out.add(*i) != 0).count();
                let path = PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(out, len)));
                CoTaskMemFree(out.cast());
                return path;
            }
        }
        std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Saved Games")
    }

    pub fn game_running() -> bool {
        // SAFETY: `dwSize` lleva el tamaño de la estructura, como pide la API.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            let mut found = false;
            while more && !found {
                found = os(&entry.szExeFile).eq_ignore_ascii_case("AssettoCorsaEVO.exe");
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
            found
        }
    }

    /// Bytes de memoria libres.
    pub fn memory_free() -> Option<u64> {
        // SAFETY: `dwLength` lleva el tamaño de la estructura, como pide la API.
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut m) != 0).then_some(m.ullAvailPhys)
        }
    }

    /// Bytes libres en el disco de una carpeta que existe.
    pub fn free_space(dir: &Path) -> Option<u64> {
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0;
        // SAFETY: la ruta termina en cero y `free` vive durante la llamada.
        (unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, null_mut(), null_mut()) } != 0).then_some(free)
    }

    /// Ata el proceso al nuestro: si la app se cierra, aunque sea a la fuerza, Windows lo termina.
    pub fn tie_to_us(child: &Child) {
        static JOB: OnceLock<usize> = OnceLock::new();
        // SAFETY: el objeto no se cierra nunca a propósito; Windows lo hace al terminar la app.
        unsafe {
            let job = *JOB.get_or_init(|| {
                let job = CreateJobObjectW(null(), null());
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let size = size_of_val(&limits) as u32;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size);
                job as usize
            });
            if job != 0 {
                AssignProcessToJobObject(job as _, child.as_raw_handle() as _);
            }
        }
    }

    pub fn open_folder(dir: &Path) {
        let _ = std::process::Command::new("explorer").arg(dir).spawn();
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::{Path, PathBuf};
    use std::process::Child;

    pub fn steam() -> Option<PathBuf> {
        None
    }

    pub fn saved_games() -> PathBuf {
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Saved Games")
    }

    pub fn game_running() -> bool {
        false
    }

    pub fn memory_free() -> Option<u64> {
        None
    }

    pub fn free_space(_: &Path) -> Option<u64> {
        None
    }

    pub fn tie_to_us(_: &Child) {}

    pub fn open_folder(dir: &Path) {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_libraries_are_read() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Juegos\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n}";
        assert_eq!(libraries(vdf), [PathBuf::from("D:\\Juegos\\Steam")]);
    }
}
