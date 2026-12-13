//! Keep a user-requested batch active while the window is covered. This
//! option explicitly allows normal idle system sleep and display sleep.
use objc::{
    class, msg_send,
    rc::{StrongPtr, autoreleasepool},
    runtime::Object,
    sel, sel_impl,
};

pub(super) struct ExportActivity(StrongPtr);

impl ExportActivity {
    pub(super) fn begin() -> Self {
        // Foundation's NSActivityUserInitiatedAllowingIdleSystemSleep.
        const USER_INITIATED_ALLOWING_IDLE_SLEEP: u64 = 0x00ff_ffff;
        // SAFETY: NSProcessInfo and NSString are available on all supported
        // macOS versions. Retain the opaque token across the worker lifetime.
        autoreleasepool(|| unsafe {
            let info: *mut Object = msg_send![class!(NSProcessInfo), processInfo];
            let reason: *mut Object =
                msg_send![class!(NSString), stringWithUTF8String: c"Exporting photos".as_ptr()];
            let token: *mut Object = msg_send![info,
                beginActivityWithOptions: USER_INITIATED_ALLOWING_IDLE_SLEEP
                reason: reason
            ];
            Self(StrongPtr::retain(token))
        })
    }
}

impl Drop for ExportActivity {
    fn drop(&mut self) {
        // SAFETY: the same live token is ended once on its original worker.
        autoreleasepool(|| unsafe {
            let info: *mut Object = msg_send![class!(NSProcessInfo), processInfo];
            let () = msg_send![info, endActivity: *self.0];
        });
    }
}
