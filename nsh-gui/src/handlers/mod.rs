use super::*;

mod device_handlers;
mod overlay_handlers;
mod packs_handlers;
mod settings_handlers;
mod taskbar_handlers;

/// Register every host handler. Domain modules keep the large closure bodies
/// out of main.rs; registration order is preserved.
pub(crate) fn install_handlers(channel: &HostChannel, state: Arc<State>) {
    overlay_handlers::register(channel, state.clone());
    taskbar_handlers::register(channel, state.clone());
    packs_handlers::register(channel, state.clone());
    device_handlers::register(channel, state.clone());
    settings_handlers::register(channel, state);
}
