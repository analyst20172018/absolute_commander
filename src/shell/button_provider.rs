//! Native buttons with an explicit UI Automation name and Invoke pattern.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::{
    DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HRESULT, IUnknown, IUnknownImpl, Interface, Result, implement};

const INVOKE: u32 = WM_APP + 71;
const SUBCLASS_ID: usize = 1;
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

struct Button {
    hwnd: isize,
    token: usize,
    label: Mutex<String>,
    live: AtomicBool,
}

impl Button {
    fn window(&self) -> Result<HWND> {
        if self.live.load(Ordering::Acquire) {
            Ok(HWND(self.hwnd as *mut _))
        } else {
            Err(Error::from_hresult(HRESULT(
                UIA_E_ELEMENTNOTAVAILABLE as i32,
            )))
        }
    }
}

fn enabled(window: HWND) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(window.0) != 0 }
}

#[implement(IRawElementProviderSimple, IInvokeProvider)]
struct ButtonProvider(Arc<Button>);

impl IRawElementProviderSimple_Impl for ButtonProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        self.0.window()?;
        if pattern != UIA_InvokePatternId {
            return Err(Error::empty());
        }
        self.to_interface::<IInvokeProvider>().cast()
    }

    #[allow(non_upper_case_globals)] // Match the Windows SDK's property identifiers.
    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let window = self.0.window()?;
        Ok(match property {
            UIA_ControlTypePropertyId => UIA_ButtonControlTypeId.0.into(),
            UIA_NamePropertyId => self.0.label.lock().unwrap().as_str().into(),
            UIA_IsInvokePatternAvailablePropertyId
            | UIA_IsControlElementPropertyId
            | UIA_IsContentElementPropertyId => true.into(),
            UIA_IsEnabledPropertyId | UIA_IsKeyboardFocusablePropertyId => enabled(window).into(),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.0.window()?) }
    }
}

impl IInvokeProvider_Impl for ButtonProvider_Impl {
    fn Invoke(&self) -> Result<()> {
        let window = self.0.window()?;
        if !enabled(window) {
            return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)));
        }
        unsafe { PostMessageW(Some(window), INVOKE, WPARAM(self.0.token), LPARAM(0)) }
    }
}

struct Installed {
    button: Arc<Button>,
    provider: IRawElementProviderSimple,
}

// Called on the HWND's owning thread. Dialog buttons keep one name. Transfer
// buttons reuse their provider as the active selection and destination change.
pub(crate) fn attach(window: HWND, label: &str) {
    let mut existing = 0;
    if unsafe { GetWindowSubclass(window, Some(button_proc), SUBCLASS_ID, Some(&mut existing)) }
        .as_bool()
    {
        let slot = unsafe { &*(existing as *const Installed) };
        let previous = {
            let mut current = slot.button.label.lock().unwrap();
            if *current == label {
                return;
            }
            std::mem::replace(&mut *current, label.to_owned())
        };
        if unsafe { UiaClientsAreListening() }.as_bool() {
            let _ = unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    &slot.provider,
                    UIA_NamePropertyId,
                    &previous.as_str().into(),
                    &label.into(),
                )
            };
        }
        return;
    }
    let token = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let button = Arc::new(Button {
        hwnd: window.0 as isize,
        token,
        label: Mutex::new(label.to_owned()),
        live: AtomicBool::new(true),
    });
    let provider = ButtonProvider(button.clone()).into();
    let slot = Box::into_raw(Box::new(Installed { button, provider }));
    if !unsafe { SetWindowSubclass(window, Some(button_proc), SUBCLASS_ID, slot as usize) }
        .as_bool()
    {
        unsafe {
            drop(Box::from_raw(slot));
        }
    }
}

unsafe extern "system" fn button_proc(
    window: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let slot = &*(data as *const Installed);
        match msg {
            WM_GETOBJECT if lp.0 as i32 == UiaRootObjectId => {
                UiaReturnRawElementProvider(window, wp, lp, &slot.provider)
            }
            INVOKE if wp.0 == slot.button.token && enabled(window) => {
                SendMessageW(window, BM_CLICK, None, None)
            }
            WM_NCDESTROY => {
                slot.button.live.store(false, Ordering::Release);
                let _ = RemoveWindowSubclass(window, Some(button_proc), id);
                let _ = UiaDisconnectProvider(&slot.provider);
                drop(Box::from_raw(data as *mut Installed));
                DefSubclassProc(window, msg, wp, lp)
            }
            _ => DefSubclassProc(window, msg, wp, lp),
        }
    }
}
