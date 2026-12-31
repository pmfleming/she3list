//! Test driver for the nested compositor: one virtual keyboard and one fake
//! input method, driven by lines on stdin. It refuses to run
//! anywhere else: typing into a desktop somebody works on would be a disaster.
//!
//! ```text
//! key ctrl+shift+Left    press a chord, by keysym name
//! type hello             press the keys for ASCII text
//! preedit にほ            show text the input method is still composing
//! commit 日本            finish the composition
//! delete 1 0             delete_surrounding_text(before, after)
//! pointer                plug the pointer in, if NEST_LATE_POINTER is set
//! sync                   only read what the compositor said
//! layout 1280 720        size of all monitors together, for the pointer
//! move 40 706            move the pointer
//! click 40 706           move, then press and release the left button
//! drag 40 60 90 60       press at the first point, release at the second
//! ```

use std::io::BufRead as _;
use std::os::fd::AsFd as _;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer::ButtonState, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
use xkbcommon::xkb;

#[derive(Default)]
struct State {
    done: u32,
    /// Whether the compositor has the input method switched on.
    active: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v2::Event::Done => {
                state.done += 1;
                // For the scripts: tests/text.sh.
                if let Some(folder) = std::env::var_os("XDG_RUNTIME_DIR") {
                    let said = if state.active { "on" } else { "off" };
                    let _ =
                        std::fs::write(std::path::Path::new(&folder).join("input-method"), said);
                }
            }
            zwp_input_method_v2::Event::Activate => state.active = true,
            zwp_input_method_v2::Event::Deactivate => state.active = false,
            other => eprintln!("ime <- {other:?}"),
        }
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ZwpInputMethodManagerV2);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);

struct Keyboard {
    device: ZwpVirtualKeyboardV1,
    keymap: xkb::Keymap,
    time: u32,
}

impl Keyboard {
    /// The evdev code and shift level of a keysym on the US layout.
    fn find(&self, sym: xkb::Keysym) -> Option<(u32, u32)> {
        let (low, high) = (
            self.keymap.min_keycode().raw(),
            self.keymap.max_keycode().raw(),
        );
        (0..2).find_map(|level| {
            (low..=high)
                .find(|code| {
                    self.keymap
                        .key_get_syms_by_level((*code).into(), 0, level)
                        .contains(&sym)
                })
                .map(|code| (code - 8, level))
        })
    }

    fn press(&mut self, sym: xkb::Keysym, mut mods: u32) -> Result<()> {
        let (code, level) = self.find(sym).context("no such key")?;
        mods |= level;
        self.device.modifiers(mods, 0, 0, 0);
        self.time += 10;
        self.device.key(self.time, code, 1);
        self.time += 10;
        self.device.key(self.time, code, 0);
        self.device.modifiers(0, 0, 0, 0);
        Ok(())
    }
}

struct Pointer {
    device: ZwlrVirtualPointerV1,
    layout: (u32, u32),
}

impl Pointer {
    fn move_to(&self, x: u32, y: u32) {
        let (width, height) = self.layout;
        self.device.motion_absolute(0, x, y, width, height);
        self.device.frame();
    }

    fn button(&self, state: ButtonState) {
        const LEFT: u32 = 0x110;
        self.device.button(0, LEFT, state);
        self.device.frame();
    }
}

/// Two signs that only `ui/nested/run` gives, so that one mistake is not enough:
/// a variable, and a marker in the private runtime folder it made.
fn in_sandbox() -> Result<()> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").context("no runtime folder")?;
    let marker = std::path::Path::new(&folder).join("she3list-nested");
    if std::env::var_os("SHE3LIST_NESTED").is_none() || !marker.exists() {
        bail!("refusing to send input outside ui/nested/run");
    }
    Ok(())
}

fn main() -> Result<()> {
    in_sandbox()?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut events) = registry_queue_init::<State>(&connection)?;
    let queue = events.handle();
    let seat: WlSeat = globals.bind(&queue, 1..=5, ())?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&queue, 1..=1, ())?;
    let methods: ZwpInputMethodManagerV2 = globals.bind(&queue, 1..=1, ())?;

    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(&context, "evdev", "pc105", "us", "", None, 0)
        .context("keymap")?;
    let text = std::ffi::CString::new(keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))?;
    let bytes = text.as_bytes_with_nul();
    let file = std::fs::File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
    std::io::Write::write_all(&mut &file, bytes)?;
    let device = keyboards.create_virtual_keyboard(&seat, &queue, ());
    device.keymap(1, file.as_fd(), bytes.len() as u32);
    let mut keyboard = Keyboard {
        device,
        keymap,
        time: 0,
    };
    let pointers: ZwlrVirtualPointerManagerV1 = globals.bind(&queue, 1..=2, ())?;
    // Without a pointer until `pointer`, for scripts that plug one in.
    let plug = || Pointer {
        device: pointers.create_virtual_pointer(Some(&seat), &queue, ()),
        layout: (1280, 720),
    };
    let late = std::env::var_os("NEST_LATE_POINTER").is_some();
    let mut pointer = (!late).then(plug);
    let method = methods.get_input_method(&seat, &queue, ());
    let mut state = State::default();
    events.roundtrip(&mut state)?;

    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let (command, rest) = line.split_once(' ').unwrap_or((&line, ""));
        events.roundtrip(&mut state)?;
        match command {
            "key" => {
                let mut mods = 0;
                for part in rest.split('+') {
                    match part {
                        "shift" => mods |= 1,
                        "ctrl" => mods |= 4,
                        "alt" => mods |= 8,
                        "super" => mods |= 64,
                        name => {
                            let sym = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
                            keyboard.press(sym, mods)?;
                        }
                    }
                }
            }
            "type" => {
                for ch in rest.chars() {
                    keyboard.press(xkb::utf32_to_keysym(ch as u32), 0)?;
                }
            }
            "preedit" => {
                let end = rest.len() as i32;
                method.set_preedit_string(rest.to_owned(), end, end);
                method.commit(state.done);
            }
            "commit" => {
                method.commit_string(rest.to_owned());
                method.commit(state.done);
            }
            "delete" => {
                let (before, after) = rest.split_once(' ').context("delete BEFORE AFTER")?;
                method.delete_surrounding_text(before.parse()?, after.parse()?);
                method.commit(state.done);
            }
            // Only handles what the compositor said.
            "sync" => {}
            "pointer" => pointer = Some(plug()),
            "layout" | "move" | "click" | "drag" => {
                let pointer = pointer.as_mut().context("no pointer yet")?;
                let n: Vec<u32> = rest.split(' ').map(str::parse).collect::<Result<_, _>>()?;
                match (command, n.as_slice()) {
                    ("layout", &[width, height]) => pointer.layout = (width, height),
                    ("move", &[x, y]) => pointer.move_to(x, y),
                    ("click", &[x, y]) | ("drag", &[x, y, ..]) => {
                        pointer.move_to(x, y);
                        events.roundtrip(&mut state)?;
                        std::thread::sleep(Duration::from_millis(60));
                        pointer.button(ButtonState::Pressed);
                        if let [_, _, x, y] = n[..] {
                            events.roundtrip(&mut state)?;
                            std::thread::sleep(Duration::from_millis(60));
                            pointer.move_to(x, y);
                        }
                        events.roundtrip(&mut state)?;
                        std::thread::sleep(Duration::from_millis(40));
                        pointer.button(ButtonState::Released);
                    }
                    _ => bail!("wrong number of coordinates"),
                }
            }
            other => bail!("unknown command {other}"),
        }
        events.roundtrip(&mut state)?;
        std::thread::sleep(Duration::from_millis(20));
        events.roundtrip(&mut state)?;
    }
    Ok(())
}
