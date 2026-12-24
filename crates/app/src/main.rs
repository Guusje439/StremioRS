#![windows_subsystem = "windows"]

mod dx12;
mod mica;
mod player;
mod ui;

use anyhow::Result;
use stremio_core_rs::{AppAction, AppStore};
use tracing_subscriber::EnvFilter;
use windows::core::{Error, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HINSTANCE};
use windows::Win32::Storage::Packaging::Appx::{
    GetCurrentPackageFullName, PACKAGE_VERSION, PACKAGE_VERSION_0, PACKAGE_VERSION_0_0,
};
use windows::Win32::System::LibraryLoader::{FreeLibrary, GetProcAddress, LoadLibraryW};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows_app::Microsoft::UI::Xaml::{Application, ApplicationInitializationCallback};

const APP_USER_MODEL_ID: &str = "Guusje439.StremioRS";

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();
}

fn set_app_user_model_id() {
    let wide: Vec<u16> = APP_USER_MODEL_ID
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr()));
    }
}

fn main() {
    // Enable Per-Monitor V2 DPI awareness before any Win32/WinUI window creation
    // so text, icons, and rounded Fluent surfaces render at native display sharpness.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    init_tracing();
    set_app_user_model_id();
    if let Err(e) = run() {
        tracing::error!("fatal: {:#}", e);
    }
}

type BootstrapInitialize2 = unsafe extern "system" fn(u32, PCWSTR, PACKAGE_VERSION, i32) -> HRESULT;
type BootstrapShutdown = unsafe extern "system" fn();

struct Bootstrap {
    module: HINSTANCE,
    shutdown: BootstrapShutdown,
}

fn is_packaged_process() -> bool {
    let mut length = 0u32;
    let status = unsafe { GetCurrentPackageFullName(&mut length, PWSTR::default()) };
    status == ERROR_SUCCESS || status == ERROR_INSUFFICIENT_BUFFER
}

impl Bootstrap {
    /// Initializes Windows App Runtime dynamic dependencies only when running unpackaged.
    /// MSIX-packaged processes already resolve Windows App Runtime 1.8 via AppxManifest.xml.
    fn initialize_if_unpackaged() -> windows::core::Result<Option<Self>> {
        if is_packaged_process() {
            tracing::info!("Running as packaged MSIX StremioRS; skipping unpackaged bootstrap");
            return Ok(None);
        }

        unsafe {
            let module = LoadLibraryW("Microsoft.WindowsAppRuntime.Bootstrap.dll")?;
            let initialize = match GetProcAddress(module, "MddBootstrapInitialize2") {
                Some(function) => function,
                None => {
                    let error = Error::from_win32();
                    let _ = FreeLibrary(module);
                    return Err(error);
                }
            };
            let shutdown = match GetProcAddress(module, "MddBootstrapShutdown") {
                Some(function) => function,
                None => {
                    let error = Error::from_win32();
                    let _ = FreeLibrary(module);
                    return Err(error);
                }
            };
            let initialize: BootstrapInitialize2 = std::mem::transmute(initialize);
            let shutdown: BootstrapShutdown = std::mem::transmute(shutdown);
            let min_framework_version = PACKAGE_VERSION {
                Anonymous: PACKAGE_VERSION_0 {
                    Anonymous: PACKAGE_VERSION_0_0 {
                        Revision: 0,
                        Build: 0,
                        Minor: 0,
                        Major: 8000,
                    },
                },
            };
            if let Err(error) =
                initialize(0x0001_0008, PCWSTR::default(), min_framework_version, 0).ok()
            {
                let _ = FreeLibrary(module);
                return Err(error);
            }
            Ok(Some(Self { module, shutdown }))
        }
    }

    fn uninitialize(&self) {
        unsafe {
            (self.shutdown)();
            let _ = FreeLibrary(self.module);
        }
    }
}

fn runtime_handle() -> Result<tokio::runtime::Handle> {
    let (sender, receiver) =
        std::sync::mpsc::channel::<std::result::Result<tokio::runtime::Handle, String>>();
    std::thread::Builder::new()
        .name("stremio-rs-runtime".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = sender.send(Err(error.to_string()));
                    return;
                }
            };
            let handle = runtime.handle().clone();
            if sender.send(Ok(handle)).is_err() {
                return;
            }
            runtime.block_on(std::future::pending::<()>());
        })?;
    match receiver.recv() {
        Ok(Ok(handle)) => Ok(handle),
        Ok(Err(error)) => Err(anyhow::anyhow!(error)),
        Err(error) => Err(anyhow::anyhow!("runtime thread stopped: {error}")),
    }
}

fn run() -> Result<()> {
    let runtime = runtime_handle()?;
    player::set_runtime(runtime.clone());
    player::probe_system_codecs();
    let store = AppStore::new(runtime)?;
    store.dispatch(AppAction::Bootstrap);

    // Handle `stremio://` protocol activation links passed on startup.
    for arg in std::env::args().skip(1) {
        if arg.to_ascii_lowercase().starts_with("stremio://") {
            store.dispatch(AppAction::HandleProtocolUri { uri: arg });
        }
    }

    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let bootstrap = Bootstrap::initialize_if_unpackaged()?;
    let app_store = store.clone();
    let result = Application::Start(ApplicationInitializationCallback::new(move |_| {
        let app = ui::App::new(app_store.clone())?;
        let _ = Application::compose(app)?;
        Ok(())
    }));
    ui::shutdown_ui();
    player::shutdown();
    dx12::shutdown();
    if let Some(bootstrap) = bootstrap {
        bootstrap.uninitialize();
    }
    result?;
    Ok(())
}
