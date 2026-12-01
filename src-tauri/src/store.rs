//! Microsoft Store version (MSIX package). Inside a package, the usual
//! registry entry for "start at login" is not visible to Windows; the system's
//! own startup task (declared in windows/AppxManifest.xml) has to be used.

use windows::core::HSTRING;
use windows::ApplicationModel::{Package, StartupTask};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// Must match the TaskId in windows/AppxManifest.xml
const STARTUP_TASK: &str = "ProjectLauncherStartup";

/// True when the app runs as an installed Store package.
pub fn is_packaged() -> bool {
    Package::Current().is_ok()
}

/// Switches the package's startup task on or off. Blocks briefly, so it runs
/// on its own thread.
pub fn set_autostart(enable: bool) {
    std::thread::spawn(move || {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let _ = toggle(enable);
    });
}

fn toggle(enable: bool) -> windows::core::Result<()> {
    let task = StartupTask::GetAsync(&HSTRING::from(STARTUP_TASK))?.join()?;
    if enable {
        task.RequestEnableAsync()?.join()?;
    } else {
        task.Disable()?;
    }
    Ok(())
}
