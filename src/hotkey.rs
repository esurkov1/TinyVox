//! Global keyboard listener: the trigger key (right Option unless chosen otherwise) and Esc. An event tap on the main run loop that passes every event on,
//! except Esc while dictating: that one cancels the dictation and must not also reach the app (it would stop a
//! chat's answer, close a dialog...). A default tap needs only Accessibility, which pasting needs anyway.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy,
    CGEventType,
};

pub enum Key {
    Down,
    Up,
    Esc,
    /// Any other key or modifier: the trigger is being used for a shortcut.
    Other,
}

/// The key that starts dictation.
#[derive(Clone, Copy, PartialEq)]
pub enum Trigger {
    RightOption,
    LeftOption,
    RightCommand,
    LeftCommand,
    Control,
    Fn,
}

impl Trigger {
    pub const ALL: [Trigger; 6] = [
        Trigger::RightOption,
        Trigger::LeftOption,
        Trigger::RightCommand,
        Trigger::LeftCommand,
        Trigger::Control,
        Trigger::Fn,
    ];

    /// Saved in the preferences.
    pub fn id(self) -> &'static str {
        match self {
            Trigger::RightOption => "right-option",
            Trigger::LeftOption => "left-option",
            Trigger::RightCommand => "right-command",
            Trigger::LeftCommand => "left-command",
            Trigger::Control => "control",
            Trigger::Fn => "fn",
        }
    }

    pub fn from_id(id: &str) -> Option<Trigger> {
        Trigger::ALL.into_iter().find(|t| t.id() == id)
    }

    /// In the menu.
    pub fn title(self) -> &'static str {
        match self {
            Trigger::RightOption => "Right ⌥ Option",
            Trigger::LeftOption => "Left ⌥ Option",
            Trigger::RightCommand => "Right ⌘ Command",
            Trigger::LeftCommand => "Left ⌘ Command",
            Trigger::Control => "⌃ Control",
            Trigger::Fn => "Fn 🌐",
        }
    }

    /// In a sentence: "Hold {name} and speak".
    pub fn name(self) -> &'static str {
        match self {
            Trigger::RightOption => "right ⌥",
            Trigger::LeftOption => "left ⌥",
            Trigger::RightCommand => "right ⌘",
            Trigger::LeftCommand => "left ⌘",
            Trigger::Control => "⌃ Control",
            Trigger::Fn => "Fn",
        }
    }

    /// Virtual key codes (Control: either side).
    fn codes(self) -> &'static [i64] {
        match self {
            Trigger::RightOption => &[61],
            Trigger::LeftOption => &[58],
            Trigger::RightCommand => &[54],
            Trigger::LeftCommand => &[55],
            Trigger::Control => &[59, 62],
            Trigger::Fn => &[63],
        }
    }

    /// Down, by the event's flags (the NX_DEVICE* bits tell left from right).
    fn down(self, f: CGEventFlags) -> bool {
        match self {
            Trigger::RightOption => f.0 & 0x40 != 0,
            Trigger::LeftOption => f.0 & 0x20 != 0,
            Trigger::RightCommand => f.0 & 0x10 != 0,
            Trigger::LeftCommand => f.0 & 0x08 != 0,
            Trigger::Control => f.contains(CGEventFlags::MaskControl),
            Trigger::Fn => f.contains(CGEventFlags::MaskSecondaryFn),
        }
    }

    /// Other modifiers held with it: a shortcut, not dictation.
    fn others(self) -> CGEventFlags {
        let all = CGEventFlags::MaskCommand
            | CGEventFlags::MaskControl
            | CGEventFlags::MaskShift
            | CGEventFlags::MaskAlternate
            | CGEventFlags::MaskSecondaryFn;
        all.difference(match self {
            Trigger::RightOption | Trigger::LeftOption => CGEventFlags::MaskAlternate,
            Trigger::RightCommand | Trigger::LeftCommand => CGEventFlags::MaskCommand,
            Trigger::Control => CGEventFlags::MaskControl,
            Trigger::Fn => CGEventFlags::MaskSecondaryFn,
        })
    }
}

const KEY_ESC: i64 = 53;

thread_local! {
    static TAP: RefCell<Option<(CFRetained<CFMachPort>, fn(Key))>> = const { RefCell::new(None) };
    static DICTATING: Cell<bool> = const { Cell::new(false) };
    /// An Esc press was taken: take its release too.
    static ESC_TAKEN: Cell<bool> = const { Cell::new(false) };
    static TRIGGER: Cell<Trigger> = const { Cell::new(Trigger::RightOption) };
}

pub fn set_trigger(t: Trigger) {
    TRIGGER.set(t);
}

/// While true, Esc goes to TinyVox only.
pub fn set_dictating(on: bool) {
    DICTATING.set(on);
}

/// Installs the tap; false without Accessibility permission (call again later).
pub fn install(handler: fn(Key)) -> bool {
    let mask = (1u64 << CGEventType::KeyDown.0) | (1u64 << CGEventType::KeyUp.0) | (1u64 << CGEventType::FlagsChanged.0);
    let Some(tap) = (unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::Default,
            mask,
            Some(callback),
            std::ptr::null_mut(),
        )
    }) else {
        return false;
    };
    let src = CFMachPort::new_run_loop_source(None, Some(&tap), 0).expect("run loop source");
    CFRunLoop::main().expect("main run loop").add_source(Some(&src), unsafe { kCFRunLoopCommonModes });
    CGEvent::tap_enable(&tap, true);
    TAP.set(Some((tap, handler)));
    true
}

unsafe extern "C-unwind" fn callback(
    _proxy: CGEventTapProxy,
    ty: CGEventType,
    event: NonNull<CGEvent>,
    _user: *mut c_void,
) -> *mut CGEvent {
    let ev = unsafe { event.as_ref() };
    let code = CGEvent::integer_value_field(Some(ev), CGEventField::KeyboardEventKeycode);
    let mut take = false;
    let key = match ty {
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
            TAP.with_borrow(|t| {
                if let Some((tap, _)) = t {
                    CGEvent::tap_enable(tap, true)
                }
            });
            None
        }
        CGEventType::FlagsChanged => {
            let flags = CGEvent::flags(Some(ev));
            let t = TRIGGER.get();
            if t.codes().contains(&code) {
                match (t.down(flags), flags.intersects(t.others())) {
                    (true, false) => Some(Key::Down),
                    (true, true) => Some(Key::Other),
                    (false, _) => Some(Key::Up),
                }
            } else {
                Some(Key::Other)
            }
        }
        CGEventType::KeyDown if code == KEY_ESC => {
            take = DICTATING.get();
            ESC_TAKEN.set(take);
            Some(Key::Esc)
        }
        CGEventType::KeyDown => Some(Key::Other),
        CGEventType::KeyUp if code == KEY_ESC => {
            take = ESC_TAKEN.replace(false);
            None
        }
        _ => None,
    };
    if let Some(key) = key {
        let handler = TAP.with_borrow(|t| t.as_ref().map(|(_, h)| *h));
        if let Some(h) = handler {
            // After the callback returns: a tap that holds the event too long gets disabled by the system.
            dispatch2::DispatchQueue::main().exec_async(move || h(key));
        }
    }
    if take { std::ptr::null_mut() } else { event.as_ptr() }
}
