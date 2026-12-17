// Copyright (C) 2026 Dennis Durling
// This file is part of RNAAPI Rust API Client Library, licensed
// under the GNU General Public License v3.0
//! End the freedesktop startup-notification sequence when the main window
//! is mapped.
//!
//! GNOME Shell stays in the starting state until that sequence completes.
//! Matching `StartupWMClass` associates the window with the desktop file.
//! It does not end the sequence. The sequence ends when the client sends
//! the signal the compositor is waiting on:
//!
//! - X11: set `_NET_STARTUP_ID` on the window and send the
//!   `_NET_STARTUP_INFO` `remove` client message for `DESKTOP_STARTUP_ID`.
//! - Wayland: `xdg_activation_v1.activate` with `XDG_ACTIVATION_TOKEN`, or
//!   with the token GNOME stored in `DESKTOP_STARTUP_ID` when that is the
//!   only variable it set.
//!
//! iced 0.13.1 does not pass winit's activation token into `create_window`,
//! so this runs from the native handle after iced has mapped the window.

use std::sync::atomic::{AtomicBool, Ordering};

use iced::window::raw_window_handle::WindowHandle;

/// X11 `WM_CLASS` class and Wayland `app_id`.
///
/// On Linux, `iced_winit` copies `platform_specific.application_id` into
/// winit `WindowAttributesExtX11::with_name` and
/// `WindowAttributesExtWayland::with_name`. Both calls use that string as
/// the general name. winit stores the general name as the X11 class and as
/// the Wayland app id. The default id is an empty string, which matches
/// neither `rnadesk` nor the launcher name `rnadesk-launch`.
///
/// `packaging/rnadesk.desktop` sets `StartupWMClass` to this value.
pub const DESKTOP_APP_ID: &str = "rnadesk";

static COMPLETED: AtomicBool = AtomicBool::new(false);

/// Finish GNOME's startup sequence for this mapped window.
///
/// The launcher leaves `DESKTOP_STARTUP_ID` and `XDG_ACTIVATION_TOKEN` in
/// the environment. This reads them and does not unset them.
pub fn complete(handle: WindowHandle<'_>) {
    if COMPLETED.load(Ordering::Acquire) {
        return;
    }
    let raw = handle.as_raw();
    let finished =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| finish(raw)))
            .unwrap_or(false);
    if finished {
        COMPLETED.store(true, Ordering::Release);
    } else {
        eprintln!("rnadesk: could not complete GNOME startup notification");
    }
}

fn finish(raw: iced::window::raw_window_handle::RawWindowHandle) -> bool {
    #[cfg(target_os = "linux")]
    {
        use iced::window::raw_window_handle::RawWindowHandle;
        match raw {
            RawWindowHandle::Wayland(window) => {
                let Some(token) = startup_token(true) else {
                    return true;
                };
                wayland::activate(window.surface.as_ptr(), &token)
            }
            RawWindowHandle::Xlib(window) => {
                let Some(token) = startup_token(false) else {
                    return true;
                };
                let Ok(xid) = u32::try_from(window.window) else {
                    return false;
                };
                x11::complete(xid, &token)
            }
            RawWindowHandle::Xcb(window) => {
                let Some(token) = startup_token(false) else {
                    return true;
                };
                x11::complete(window.window.get(), &token)
            }
            _ => true,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = raw;
        true
    }
}

/// Wayland prefers `XDG_ACTIVATION_TOKEN`. X11 prefers `DESKTOP_STARTUP_ID`.
/// GNOME on Ubuntu often writes the same token to both. If it only filled
/// the startup id, that value is still the activation token.
fn startup_token(wayland: bool) -> Option<String> {
    let activation = env_nonempty("XDG_ACTIVATION_TOKEN");
    let startup = env_nonempty("DESKTOP_STARTUP_ID");
    if wayland {
        activation.or(startup)
    } else {
        startup.or(activation)
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// `_NET_STARTUP_INFO` remove payload, including the trailing NUL.
fn remove_message(startup_id: &str) -> Option<Vec<u8>> {
    if startup_id.as_bytes().contains(&0) {
        return None;
    }
    let mut message = Vec::new();
    message.extend_from_slice(b"remove: ID=");
    quote_string(startup_id, &mut message);
    message.push(0);
    Some(message)
}

/// Quote a string the way the startup-notification spec requires.
fn quote_string(value: &str, target: &mut Vec<u8>) {
    target.reserve(value.len() + 3);
    target.push(b'"');
    for part in value.as_bytes().split(|byte| *byte == b'"') {
        target.extend_from_slice(part);
        target.push(b'\\');
        target.push(b'"');
    }
    let last = target.len() - 2;
    target.remove(last);
}

#[cfg(target_os = "linux")]
mod wayland {
    use std::ffi::c_void;

    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    struct State;

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _state: &mut State, _proxy: &wl_registry::WlRegistry,
            _event: wl_registry::Event, _data: &GlobalListContents,
            _conn: &Connection, _qh: &QueueHandle<State>,
        ) {
        }
    }

    impl Dispatch<XdgActivationV1, ()> for State {
        fn event(
            _state: &mut State, _proxy: &XdgActivationV1,
            _event: <XdgActivationV1 as wayland_client::Proxy>::Event,
            _data: &(), _conn: &Connection, _qh: &QueueHandle<State>,
        ) {
        }
    }

    pub fn activate(surface: *mut c_void, token: &str) -> bool {
        let Some(display) = proxy_display(surface) else {
            return false;
        };
        let backend = unsafe {
            wayland_client::backend::Backend::from_foreign_display(
                display.cast(),
            )
        };
        let conn = Connection::from_backend(backend);
        let Ok((globals, queue)) = registry_queue_init::<State>(&conn) else {
            return false;
        };
        let Ok(activation) =
            globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ())
        else {
            return false;
        };
        let Ok(surface_id) = (unsafe {
            wayland_client::backend::ObjectId::from_ptr(
                WlSurface::interface(),
                surface.cast(),
            )
        }) else {
            return false;
        };
        let Ok(wl_surface) = WlSurface::from_id(&conn, surface_id) else {
            return false;
        };
        activation.activate(token.to_owned(), &wl_surface);
        conn.flush().is_ok()
    }

    fn proxy_display(surface: *mut c_void) -> Option<*mut c_void> {
        if surface.is_null() {
            return None;
        }
        unsafe {
            let library = libc::dlopen(
                c"libwayland-client.so.0".as_ptr(),
                libc::RTLD_LAZY,
            );
            if !library.is_null() {
                let symbol =
                    libc::dlsym(library, c"wl_proxy_get_display".as_ptr());
                if !symbol.is_null() {
                    let get_display: unsafe extern "C" fn(
                        *mut c_void,
                    )
                        -> *mut c_void = std::mem::transmute(symbol);
                    let display = get_display(surface);
                    if !display.is_null() {
                        return Some(display);
                    }
                }
            }
        }
        display_from_proxy_layout(surface)
    }

    /// `wl_proxy` begins with `wl_object` (two pointers and a `u32`, padded
    /// to 24 bytes on 64-bit) and then `struct wl_display *display`. That
    /// prefix is unchanged through Wayland 1.24. Used when
    /// `wl_proxy_get_display` is not in the loaded library.
    #[cfg(target_pointer_width = "64")]
    fn display_from_proxy_layout(proxy: *mut c_void) -> Option<*mut c_void> {
        let display = unsafe { *proxy.byte_add(24).cast::<*mut c_void>() };
        if display.is_null() {
            None
        } else {
            Some(display)
        }
    }

    #[cfg(not(target_pointer_width = "64"))]
    fn display_from_proxy_layout(_proxy: *mut c_void) -> Option<*mut c_void> {
        None
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux,
        EventMask, PropMode, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    pub fn complete(window: u32, startup_id: &str) -> bool {
        let Some(message) = super::remove_message(startup_id) else {
            return false;
        };
        let Ok((conn, screen_num)) = RustConnection::connect(None) else {
            return false;
        };
        let Some(screen) = conn.setup().roots.get(screen_num) else {
            return false;
        };
        let root = screen.root;
        let depth = screen.root_depth;
        let visual = screen.root_visual;
        let Some(startup_atom) = intern(&conn, b"_NET_STARTUP_ID") else {
            return false;
        };
        let Some(begin) = intern(&conn, b"_NET_STARTUP_INFO_BEGIN") else {
            return false;
        };
        let Some(info) = intern(&conn, b"_NET_STARTUP_INFO") else {
            return false;
        };
        let Ok(cookie) = conn.change_property8(
            PropMode::REPLACE,
            window,
            startup_atom,
            AtomEnum::STRING,
            startup_id.as_bytes(),
        ) else {
            return false;
        };
        if cookie.check().is_err() {
            return false;
        }
        let Ok(helper) = conn.generate_id() else {
            return false;
        };
        let Ok(cookie) = conn.create_window(
            depth,
            helper,
            root,
            -100,
            -100,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new().override_redirect(1).event_mask(
                EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE,
            ),
        ) else {
            return false;
        };
        if cookie.check().is_err() {
            return false;
        }
        let mut message_type = begin;
        for chunk in message.chunks(20) {
            let mut data = [0u8; 20];
            data[..chunk.len()].copy_from_slice(chunk);
            let event = ClientMessageEvent::new(8, helper, message_type, data);
            let Ok(cookie) =
                conn.send_event(false, root, EventMask::PROPERTY_CHANGE, event)
            else {
                return false;
            };
            if cookie.check().is_err() {
                return false;
            }
            message_type = info;
        }
        true
    }

    fn intern(conn: &RustConnection, name: &[u8]) -> Option<u32> {
        conn.intern_atom(false, name)
            .ok()?
            .reply()
            .ok()
            .map(|reply| reply.atom)
    }
}

#[cfg(test)]
mod tests {
    use super::quote_string;

    #[test]
    fn quoting_matches_the_startup_notification_spec() {
        let assert_eq = |input: &str, output: &[u8]| {
            let mut buffer = Vec::new();
            quote_string(input, &mut buffer);
            assert_eq!(buffer, output);
        };
        assert_eq("", b"\"\"");
        assert_eq("foo", b"\"foo\"");
        assert_eq("foo\"bar", b"\"foo\\\"bar\"");
    }

    #[test]
    fn the_remove_message_names_the_startup_id() {
        let message = super::remove_message("abc_TIME1").unwrap();
        assert_eq!(message, b"remove: ID=\"abc_TIME1\"\0");
    }

    #[test]
    fn the_desktop_file_uses_the_window_class() {
        let desktop = include_str!("../../packaging/rnadesk.desktop");
        assert!(desktop.lines().any(|line| line == "StartupNotify=true"));
        assert!(desktop.lines().any(|line| {
            line == format!("StartupWMClass={}", super::DESKTOP_APP_ID)
        }));
        assert!(desktop.lines().any(|line| line == "Icon=rnadesk"));
        assert!(
            desktop
                .lines()
                .any(|line| { line == "Exec=/usr/libexec/rnadesk-launch" })
        );
    }

    #[test]
    fn the_launcher_keeps_the_startup_environment() {
        let script = include_str!("../../packaging/rnadesk-launch");
        assert!(script.contains("export DESKTOP_STARTUP_ID"));
        assert!(script.contains("export XDG_ACTIVATION_TOKEN"));
        assert!(script.contains("exec /usr/bin/rnadesk \"$@\""));
        assert!(!script.contains("unset DESKTOP_STARTUP_ID"));
        assert!(!script.contains("unset XDG_ACTIVATION_TOKEN"));
    }
}
