//! The running instance: a later launch hands its arguments to this one through the lock
//! `freespeak_core::single_instance` holds on the data directory.

use std::sync::Mutex;

use freespeak_core::single_instance::{Activation, Primary};

/// This process's hold on the data directory, while it is the instance.
pub static PRIMARY: Mutex<Option<Primary>> = Mutex::new(None);

/// Next activation from a later launch, if any.
pub fn next_activation() -> Option<Activation> {
    PRIMARY.lock().ok()?.as_ref()?.try_recv()
}

/// Gives up the lock (before relaunching), so the new process becomes the instance.
pub fn release() {
    if let Ok(mut g) = PRIMARY.lock() {
        g.take();
    }
}
