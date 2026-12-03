use super::*;
use std::{ffi::c_void, os::windows::ffi::OsStrExt, sync::LazyLock};
use windows::{
    Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IAgileObject, IAgileObject_Impl},
    core::{BSTR, HRESULT, Interface, PCWSTR, implement},
};

#[implement(IMFMediaEngineNotify, IAgileObject)]
struct Events {
    owner: Handle,
    token: usize,
}

impl IAgileObject_Impl for Events_Impl {}

impl IMFMediaEngineNotify_Impl for Events_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> windows::core::Result<()> {
        if matches!(
            MF_MEDIA_ENGINE_EVENT(event as i32),
            MF_MEDIA_ENGINE_EVENT_ERROR
                | MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA
                | MF_MEDIA_ENGINE_EVENT_LOADEDDATA
                | MF_MEDIA_ENGINE_EVENT_CANPLAY
                | MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY
                | MF_MEDIA_ENGINE_EVENT_FORMATCHANGE
                | MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE
                | MF_MEDIA_ENGINE_EVENT_PAUSE
                | MF_MEDIA_ENGINE_EVENT_PLAYING
                | MF_MEDIA_ENGINE_EVENT_SEEKED
                | MF_MEDIA_ENGINE_EVENT_ENDED
        ) {
            unsafe { PostMessageW(self.owner, READY, self.token, event as isize) };
        }
        Ok(())
    }
}

type CreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
type OpenFile = unsafe extern "system" fn(
    MF_FILE_ACCESSMODE,
    MF_FILE_OPENMODE,
    MF_FILE_FLAGS,
    PCWSTR,
    *mut *mut c_void,
) -> HRESULT;

struct Platform {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    create_attributes: CreateAttributes,
    open_file: OpenFile,
}

impl Platform {
    fn load() -> Option<Self> {
        // Windows editions without Media Foundation can still start Maker.
        let library = system_library("mfplat.dll");
        if library == 0 {
            return None;
        }
        macro_rules! entry {
            ($name:literal, $signature:ty) => {{
                let address = unsafe { GetProcAddress(library, concat!($name, "\0").as_ptr()) };
                if address.is_null() {
                    return None;
                }
                unsafe { std::mem::transmute::<*mut c_void, $signature>(address) }
            }};
        }
        Some(Self {
            startup: entry!("MFStartup", unsafe extern "system" fn(u32, u32) -> HRESULT),
            shutdown: entry!("MFShutdown", unsafe extern "system" fn() -> HRESULT),
            create_attributes: entry!("MFCreateAttributes", CreateAttributes),
            open_file: entry!("MFCreateFile", OpenFile),
        })
    }
}

struct Foundation(&'static Platform);

impl Drop for Foundation {
    fn drop(&mut self) {
        let _ = unsafe { (self.0.shutdown)() };
    }
}

pub(super) struct Media {
    pub(super) engine: IMFMediaEngineEx,
    _foundation: Foundation,
}

impl Media {
    pub(super) fn open(
        owner: Handle,
        surface: Handle,
        token: usize,
        path: &Path,
    ) -> io::Result<Self> {
        static PLATFORM: LazyLock<Option<Platform>> = LazyLock::new(Platform::load);
        let platform = PLATFORM
            .as_ref()
            .ok_or_else(|| io::Error::other(i18n::text("video.platform")))?;
        let events: IMFMediaEngineNotify = Events { owner, token }.into();
        let path_wide = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        (|| unsafe {
            (platform.startup)(MF_VERSION, MFSTARTUP_NOSOCKET).ok()?;
            let foundation = Foundation(platform);
            let mut attributes = std::ptr::null_mut();
            (platform.create_attributes)(&mut attributes, 2).ok()?;
            let attributes = IMFAttributes::from_raw(attributes);
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &events)?;
            attributes.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, surface as u64)?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;

            let mut stream = std::ptr::null_mut();
            (platform.open_file)(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(path_wide.as_ptr()),
                &mut stream,
            )
            .ok()?;
            let stream = IMFByteStream::from_raw(stream);
            let engine = factory.CreateInstance(0, &attributes)?;
            let engine: IMFMediaEngineEx = match engine.cast() {
                Ok(engine) => engine,
                Err(error) => {
                    let _ = engine.Shutdown();
                    return Err(error);
                }
            };
            let media = Self {
                engine,
                _foundation: foundation,
            };
            // Keep a seekable file stream. The engine requests samples for playback as needed.
            media.engine.SetPreload(MF_MEDIA_ENGINE_PRELOAD_METADATA)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            media.engine.SetSourceFromByteStream(
                &stream,
                &BSTR::from_wide(&name.encode_wide().collect::<Vec<_>>()),
            )?;
            Ok(media)
        })()
        .map_err(|error| io::Error::other(i18n::message("video.open_error", &[error.to_string()])))
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        let _ = unsafe { self.engine.Shutdown() };
    }
}
