//! Text into the focused field: clipboard + Cmd+V, then the previous clipboard comes back.

use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSNumber, NSString, ns_string};

const KEY_V: u16 = 9;
/// How long the target app gets to read the clipboard before it is restored.
const RESTORE_AFTER: Duration = Duration::from_millis(500);

/// Saved clipboard: per item, (type, bytes).
type Saved = Vec<Vec<(String, Vec<u8>)>>;

pub fn paste(text: &str) {
    let pb = NSPasteboard::generalPasteboard();
    let saved = save(&pb);
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    let ours = pb.changeCount();
    cmd_v();
    let _ = DispatchQueue::main().after(DispatchTime::try_from(RESTORE_AFTER).unwrap(), move || {
        let pb = NSPasteboard::generalPasteboard();
        // The user copied something in the meantime: keep theirs.
        if pb.changeCount() == ours {
            restore(&pb, &saved);
        }
    });
}

fn save(pb: &NSPasteboard) -> Saved {
    let Some(items) = pb.pasteboardItems() else { return Vec::new() };
    items
        .iter()
        .map(|item| {
            item.types()
                .iter()
                .filter_map(|ty| item.dataForType(&ty).map(|d| (ty.to_string(), d.to_vec())))
                .collect()
        })
        .collect()
}

fn restore(pb: &NSPasteboard, saved: &Saved) {
    pb.clearContents();
    if saved.is_empty() {
        return;
    }
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = saved
        .iter()
        .map(|types| {
            let item = NSPasteboardItem::new();
            for (ty, bytes) in types {
                item.setData_forType(&NSData::with_bytes(bytes), &NSString::from_str(ty));
            }
            ProtocolObject::from_retained(item)
        })
        .collect();
    pb.writeObjects(&NSArray::from_retained_slice(&items));
}

fn cmd_v() {
    let src = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    for down in [true, false] {
        let ev = CGEvent::new_keyboard_event(src.as_deref(), KEY_V, down);
        CGEvent::set_flags(ev.as_deref(), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::HIDEventTap, ev.as_deref());
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const NSDictionary) -> bool;
}

/// Posting Cmd+V needs Accessibility; asks the system to show its prompt when missing.
pub fn ensure_accessibility() -> bool {
    let opts = NSDictionary::from_slices(&[ns_string!("AXTrustedCheckOptionPrompt")], &[&*NSNumber::new_bool(true)]);
    unsafe { AXIsProcessTrustedWithOptions(Retained::as_ptr(&opts).cast()) }
}
