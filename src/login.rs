//! Launch at login: registered once, on the first launch from an Applications folder (a run from the disk image
//! or Downloads would leave a login item pointing nowhere). Removed by the user later: left removed.

use objc2_foundation::{NSBundle, NSUserDefaults, ns_string};
use objc2_service_management::SMAppService;

pub fn register_once() {
    let defaults = NSUserDefaults::standardUserDefaults();
    let done = ns_string!("loginItemRegistered");
    if defaults.boolForKey(done) {
        return;
    }
    let path = NSBundle::mainBundle().bundlePath().to_string();
    let home_apps = format!("{}/Applications/", std::env::var("HOME").unwrap_or_default());
    if !(path.starts_with("/Applications/") || path.starts_with(&home_apps)) {
        return;
    }
    match unsafe { SMAppService::mainAppService().registerAndReturnError() } {
        Ok(()) => defaults.setBool_forKey(true, done),
        Err(e) => eprintln!("tinyvox: login item: {}", e.localizedDescription()),
    }
}
