#![windows_subsystem = "windows"]

mod dx12;
mod ui;

use anyhow::Result;
use stremio_core_rs::{AppAction, AppStore};
use tracing_subscriber::EnvFilter;
use windows::core::{Error, HRESULT, PCWSTR};
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::Storage::Packaging::Appx::{
    PACKAGE_VERSION, PACKAGE_VERSION_0, PACKAGE_VERSION_0_0,
};
use windows::Win32::System::LibraryLoader::{FreeLibrary, GetProcAddress, LoadLibraryW};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};
use windows_app::Microsoft::UI::Xaml::{Application, ApplicationInitializationCallback};

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();
}

fn main() {
    init_tracing();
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

impl Bootstrap {
    fn initialize() -> windows::core::Result<Self> {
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
            Ok(Self { module, shutdown })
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
        .name("stremio-runtime".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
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
    let store = AppStore::new(runtime)?;
    store.dispatch(AppAction::Bootstrap);

    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let bootstrap = Bootstrap::initialize()?;
    let app_store = store.clone();
    let result = Application::Start(ApplicationInitializationCallback::new(move |_| {
        let app = ui::App::new(app_store.clone())?;
        let _ = Application::compose(app)?;
        Ok(())
    }));
    bootstrap.uninitialize();
    result?;
    Ok(())
}
