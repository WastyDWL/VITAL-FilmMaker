use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use vital_filmmaker::asset::GameRoot;
use windows::{
    core::{IUnknown, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
            FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
#[derive(Serialize, Deserialize)]
struct Settings {
    game_root: PathBuf,
}
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn config_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("VitalFilmmaker").join("settings.json"))
}
fn read_settings(path: &Path) -> io::Result<GameRoot> {
    let s: Settings = serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)?;
    GameRoot::validate(s.game_root)
}
fn save_settings(path: &Path, game: &GameRoot) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }
    let bytes = serde_json::to_vec_pretty(&Settings {
        game_root: game.0.clone(),
    })
    .map_err(io::Error::other)?;
    fs::write(path, bytes)
}
unsafe fn message(text: &str) {
    MessageBoxW(
        std::ptr::null_mut(),
        w(text).as_ptr(),
        w("Vital Filmmaker").as_ptr(),
        MB_OK | MB_ICONERROR,
    );
}
unsafe fn choose_folder() -> windows::core::Result<Option<PathBuf>> {
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    let result = (|| -> windows::core::Result<Option<PathBuf>> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(PCWSTR(
            w("Vital Filmmaker — выберите папку с Xenus.exe").as_ptr(),
        ))?;
        dialog.SetOkButtonLabel(PCWSTR(w("Выбрать папку игры").as_ptr()))?;
        match dialog.Show(None) {
            Ok(()) => {}
            Err(e) if e.code().0 as u32 == 0x800704C7 => return Ok(None),
            Err(e) => return Err(e),
        }
        let item = dialog.GetResult()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(PathBuf::from(value?)))
    })();
    CoUninitialize();
    result
}
pub fn resolve(force: bool) -> Option<GameRoot> {
    let config = config_file();
    if !force {
        if let Some(g) = config.as_deref().and_then(|p| read_settings(p).ok()) {
            return Some(g);
        }
    }
    loop {
        let path = match unsafe { choose_folder() } {
            Ok(Some(p)) => p,
            Ok(None) => return None,
            Err(e) => {
                unsafe {
                    message(&format!("Не удалось открыть выбор папки: {e}"))
                };
                return None;
            }
        };
        match GameRoot::validate(&path) {
            Ok(g) => {
                if let Some(p) = config.as_deref() {
                    if let Err(e) = save_settings(p, &g) {
                        unsafe {
                            message(&format!(
                                "Папка игры найдена, но настройки не сохранены: {e}"
                            ))
                        };
                    }
                }
                return Some(g);
            }
            Err(e) => unsafe {
                message(&format!("Выберите папку установленной игры, содержащую Xenus.exe и игровые ресурсы.\n\n{e}\n\nОбычно это ...\\gamedata\\BoilingPoint."))
            },
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_round_trip_and_invalid_game() {
        let path =
            std::env::temp_dir().join(format!("vital-settings-test-{}.json", std::process::id()));
        let g = GameRoot(PathBuf::from("C:/invalid-vital-xenus-root"));
        save_settings(&path, &g).unwrap();
        let data: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(data.game_root, g.0);
        assert!(read_settings(&path).is_err());
        let _ = fs::remove_file(path);
    }
}
