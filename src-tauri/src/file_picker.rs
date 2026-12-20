//! Opens Windows' own file picker for the page.
//!
//! WebView2 can't open its picker while Desklasso runs as administrator, which is the default, so
//! "Add photo" and "Send a file" did nothing. The page only gets numbers for files the user
//! picked here, never a path, so it can't read anything else.

use std::collections::HashMap;
use std::fs::File;
use std::sync::Mutex;

/// The most the page reads at once.
const MAX_READ: u32 = 4 * 1024 * 1024;

#[derive(Default)]
pub struct PickedFiles(Mutex<(u32, HashMap<u32, File>)>);

#[derive(serde::Serialize)]
pub struct Picked {
    id: u32,
    name: String,
    size: u64,
}

impl PickedFiles {
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    fn add(&self, path: &std::path::Path) -> Result<Picked, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let problem = |error: std::io::Error| format!("{name} can't be opened: {error}");
        let file = File::open(path).map_err(problem)?;
        let size = file.metadata().map_err(problem)?.len();
        let mut files = self.0.lock().unwrap_or_else(|e| e.into_inner());
        files.0 += 1;
        let id = files.0;
        files.1.insert(id, file);
        Ok(Picked { id, name, size })
    }

    fn read(&self, id: u32, offset: u64, len: u32) -> Result<Vec<u8>, String> {
        use std::io::{Read, Seek, SeekFrom};
        let files = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = files.1.get(&id).ok_or("That file is closed. Pick it again.")?;
        let mut data = vec![];
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.take(u64::from(len.min(MAX_READ))).read_to_end(&mut data))
            .map_err(|error| error.to_string())?;
        Ok(data)
    }

    fn close(&self, ids: &[u32]) {
        let mut files = self.0.lock().unwrap_or_else(|e| e.into_inner());
        files.1.retain(|id, _| !ids.contains(id));
    }
}

/// `kind` is "image", "css" or anything else for every file. Empty when the user cancels.
#[tauri::command]
pub async fn pick_files(
    window: tauri::WebviewWindow,
    files: tauri::State<'_, PickedFiles>,
    kind: String,
    multiple: bool,
) -> Result<Vec<Picked>, String> {
    #[cfg(target_os = "windows")]
    {
        let owner = window.hwnd().map_err(|error| error.to_string())?.0 as usize;
        let (done, picked) = tokio::sync::oneshot::channel();
        // The picker needs a thread of its own kind (STA) and blocks it while open.
        std::thread::spawn(move || {
            let _ = done.send(win::show(owner, &kind, multiple).map_err(|error| error.to_string()));
        });
        let paths = picked.await.map_err(|error| error.to_string())??;
        paths.iter().map(|path| files.add(path)).collect()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, files, kind, multiple);
        Err("This picker is for Windows".into())
    }
}

#[tauri::command]
pub async fn read_picked(
    files: tauri::State<'_, PickedFiles>,
    id: u32,
    offset: u64,
    len: u32,
) -> Result<tauri::ipc::Response, String> {
    files.read(id, offset, len).map(tauri::ipc::Response::new)
}

#[tauri::command]
pub fn close_picked(files: tauri::State<'_, PickedFiles>, ids: Vec<u32>) {
    files.close(&ids);
}

#[cfg(target_os = "windows")]
mod win {
    use std::path::PathBuf;
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        Common::COMDLG_FILTERSPEC, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog,
        IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::{Result, w};

    pub fn show(owner: usize, kind: &str, multiple: bool) -> Result<Vec<PathBuf>> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let picked = open(HWND(owner as *mut _), kind, multiple);
            CoUninitialize();
            picked
        }
    }

    unsafe fn open(owner: HWND, kind: &str, multiple: bool) -> Result<Vec<PathBuf>> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST;
            if multiple {
                options |= FOS_ALLOWMULTISELECT;
            }
            dialog.SetOptions(options)?;
            let filter = match kind {
                "image" => Some((w!("Pictures"), w!("*.png;*.jpg;*.jpeg;*.jfif;*.webp;*.gif;*.bmp"))),
                "css" => Some((w!("CSS"), w!("*.css;*.txt"))),
                _ => None,
            };
            if let Some((name, spec)) = filter {
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: name, pszSpec: spec }])?;
            }
            if let Err(error) = dialog.Show(Some(owner)) {
                return if error.code() == ERROR_CANCELLED.to_hresult() { Ok(vec![]) } else { Err(error) };
            }
            let items = dialog.GetResults()?;
            (0..items.GetCount()?)
                .map(|index| {
                    let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                    let path = name.to_hstring().to_os_string().into();
                    CoTaskMemFree(Some(name.0.cast()));
                    Ok(path)
                })
                .collect()
        }
    }

    /// Opens the real picker for a moment, then cancels it.
    #[test]
    #[ignore = "shows a window; run with --ignored"]
    fn the_windows_picker_opens_and_cancels() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE};
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject, IClassFactory, REGCLS_MULTIPLEUSE};
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        use windows::core::{GUID, HRESULT, Interface, s};
        // A file manager may stand in for the picker of normal programs. An administrator
        // program, as Desklasso usually is, gets Windows' own one, so that is the one to test.
        let picker = std::thread::spawn(|| unsafe {
            type GetClass = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut std::ffi::c_void) -> HRESULT;
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            let get = GetProcAddress(LoadLibraryW(w!("comdlg32.dll")).unwrap(), s!("DllGetClassObject")).unwrap();
            let get: GetClass = std::mem::transmute(get);
            let mut factory = std::ptr::null_mut();
            get(&FileOpenDialog, &IClassFactory::IID, &mut factory).unwrap();
            let factory = IClassFactory::from_raw(factory);
            CoRegisterClassObject(&FileOpenDialog, &factory, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE).unwrap();
            show(0, "image", false)
        });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut opened = false;
        while !opened && !picker.is_finished() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let mut after = None;
            while let Ok(window) = unsafe { FindWindowExW(None, after, w!("#32770"), None) } {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
                if pid == std::process::id() {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
                    opened = true;
                    break;
                }
                after = Some(window);
            }
        }
        assert!(opened || picker.is_finished(), "no picker window appeared");
        assert_eq!(picker.join().unwrap().unwrap(), Vec::<PathBuf>::new());
        assert!(opened, "the picker returned without showing");
    }
}

#[cfg(test)]
#[test]
fn only_picked_files_can_be_read_and_only_until_closed() {
    let path = std::env::temp_dir().join(format!("vmax-picked-{}.txt", std::process::id()));
    std::fs::write(&path, "hello world").unwrap();
    let files = PickedFiles::default();
    let picked = files.add(&path).unwrap();
    assert_eq!(picked.size, 11);
    assert_eq!(files.read(picked.id, 6, 100).unwrap(), b"world");
    assert_eq!(files.read(picked.id, 0, 5).unwrap(), b"hello");
    assert!(files.read(picked.id + 1, 0, 5).is_err());
    files.close(&[picked.id]);
    assert!(files.read(picked.id, 0, 5).is_err());
    std::fs::remove_file(path).unwrap();
}
