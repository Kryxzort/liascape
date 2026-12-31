//! Wayland's side of the switcher: the layer surface's configure and frame callbacks, the keyboard and pointer, and
//! the one-shot copy of the desktop behind it (wlr-screencopy over shm; on KWin its own screenshot: `kwin_capture.rs`).
//! Handlers only record and hand over to [`App`]; drawing happens after the dispatch.

use sctk::compositor::CompositorHandler;
use sctk::dispatch2::Dispatch2;
use sctk::output::{OutputHandler, OutputState};
use sctk::reexports::client::protocol::{wl_buffer, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use sctk::reexports::client::{Connection, Proxy, QueueHandle, WEnum};
use sctk::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
use sctk::reexports::protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1 as scf, zwlr_screencopy_manager_v1 as scm,
};
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use sctk::seat::pointer::{AxisScroll, PointerEvent, PointerEventKind, PointerHandler};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{LayerShellHandler, LayerSurface, LayerSurfaceConfigure};
use sctk::shm::raw::RawPool;
use sctk::shm::{Shm, ShmHandler};
use smithay_client_toolkit as sctk;

use crate::app::{App, Capture, upload_format};

const BTN_LEFT: u32 = 0x110;

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, f: i32) {
        if f.max(1) != self.scale {
            self.scale = f.max(1);
            self.resize();
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_done();
    }

    /// The compositor put the switcher on an output (the focused one): copy that output's picture for the blur, through
    /// wlr-screencopy, else KWin's screenshot (`kwin_capture.rs`). Whatever the background is: the list that names it
    /// isn't in yet, and a live change to Blur needs a copy from before the switcher drew. Guard:
    /// scripts/test-switcher.sh § drive "…opened on Dim", § kwin "opened on Dim"
    fn surface_enter(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if self.enter_at.is_none() {
            self.enter_at = Some(self.now());
            self.opened_on = self.outputs.info(output).and_then(|i| {
                Some(crate::data::Screen {
                    connector: i.name?,
                    make: i.make,
                    model: i.model,
                    description: i.description.unwrap_or_default(),
                })
            });
            // the list is made for the screen Enter will name. Guard: scripts/test-switcher.sh § drive "…its list"
            let _ = self.opened_tx.send(self.opened_on.clone());
        }
        match (&self.capture, &self.screencopy, &self.shm) {
            (Capture::Waiting, Some(m), Some(_)) => {
                let frame = m.capture_output(0, output, qh, CopyFrame);
                let of = self.outputs.info(output).map_or((wl_output::Transform::Normal, None), |i| {
                    (i.transform, i.modes.iter().find(|m| m.current).map(|m| m.dimensions))
                });
                self.capture = Capture::Copying {
                    frame,
                    buf: None,
                    offer: None,
                    y_invert: false,
                    output: of,
                };
            }
            (Capture::Waiting, _, _) => {
                let screen = self.opened_on.as_ref().map(|s| s.connector.clone());
                crate::kwin_capture::ask(self, screen);
            }
            _ => {}
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl App {
    /// The buffer follows the logical size × scale.
    pub fn resize(&mut self) {
        let (w, h) = self.logical;
        if w == 0 || h == 0 {
            return;
        }
        let s = self.scale.max(1) as u32;
        match &self.win {
            Some(win) => win.resize(w * s, h * s),
            None => {
                let ptr = sctk::reexports::client::Proxy::id(self.layer.wl_surface()).as_ptr();
                match self.gfx.window_target(ptr.cast(), w * s, h * s) {
                    Ok(win) => {
                        let _ = win.set_swap_interval(&self.gfx, 0);
                        self.win = Some(win);
                    }
                    Err(e) => {
                        eprintln!("liascape-switcher: {e}");
                        self.exit = Some(1);
                    }
                }
            }
        }
        self.dirty = true;
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        // the output went away under it
        self.exit.get_or_insert(0);
        self.close();
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        let (w, h) = c.new_size;
        let size = (w.max(1), h.max(1));
        let first = !self.configured;
        self.configured = true;
        if size != self.logical || first {
            self.logical = size;
            self.resize();
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        self.bind_input(qh, &seat, cap);
    }

    fn remove_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        self.lose_input(qh, &seat, cap);
    }

    fn remove_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.lose_input(qh, &seat, Capability::Keyboard);
        self.lose_input(qh, &seat, Capability::Pointer);
    }
}

impl App {
    /// The first keyboard and the first pointer any seat offers: one of each is read.
    fn bind_input(&mut self, qh: &QueueHandle<Self>, seat: &wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            let handle = self.handle.clone();
            match self.seats.get_keyboard_with_repeat(
                qh,
                seat,
                None,
                handle,
                Box::new(|app: &mut App, _, ev: KeyEvent| app.key(&ev, true)),
            ) {
                Ok(k) => {
                    self.keyboard = Some((k, seat.clone()));
                    self.ime_attach(qh, seat);
                }
                Err(e) => eprintln!("liascape-switcher: no keyboard: {e}"),
            }
        }
        if cap == Capability::Pointer && self.pointers.is_empty() {
            match self.seats.get_pointer(qh, seat) {
                Ok(p) => {
                    let shape = self.cursor_shape.as_ref().map(|m| m.get_shape_device(&p, qh));
                    self.pointers.push((p, shape, seat.clone()));
                }
                Err(e) => eprintln!("liascape-switcher: no pointer: {e}"),
            }
        }
    }

    /// `seat` lost its keyboard or pointer (or went): let go of ours only when it came from that seat, then take
    /// another seat's if one has it. A second seat's mouse unplugged leaves this one's working.
    /// Guard: scripts/test-switcher.sh § drive "the wheel moves along (a mouse on another seat came and went)"
    fn lose_input(&mut self, qh: &QueueHandle<Self>, seat: &wl_seat::WlSeat, cap: Capability) {
        let ours = match cap {
            Capability::Keyboard => self.keyboard.as_ref().is_some_and(|(_, s)| s == seat),
            Capability::Pointer => self.pointers.iter().any(|(_, _, s)| s == seat),
            _ => false,
        };
        if !ours {
            return;
        }
        if cap == Capability::Keyboard
            && let Some((k, _)) = self.keyboard.take()
        {
            k.release();
            // its text input follows that seat's focus, so it goes with it
            self.ime_detach();
        }
        if cap == Capability::Pointer {
            for (p, shape, _) in self.pointers.drain(..) {
                if let Some(dev) = shape {
                    dev.destroy();
                }
                p.release();
            }
            self.pointer_left();
        }
        let other = self.seats.seats().find(|s| {
            s != seat
                && self.seats.info(s).is_some_and(|i| match cap {
                    Capability::Keyboard => i.has_keyboard,
                    Capability::Pointer => i.has_pointer,
                    _ => false,
                })
        });
        if let Some(s) = other {
            self.bind_input(qh, &s, cap);
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        self.key(&ev, false);
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, ev: KeyEvent) {
        self.key(&ev, true);
    }

    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        m: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.mods = m;
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        p: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for ev in events {
            if &ev.surface != self.layer.wl_surface() {
                continue;
            }
            let (x, y) = ev.position;
            match ev.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some((_, Some(dev), _)) = self.pointers.iter().find(|(q, _, _)| q == p) {
                        dev.set_shape(serial, Shape::Default);
                    }
                    self.pointer_at(x, y);
                }
                PointerEventKind::Leave { .. } => {
                    self.pointer_left();
                }
                PointerEventKind::Motion { .. } => self.pointer_at(x, y),
                PointerEventKind::Press { button: BTN_LEFT, .. } => self.click(x, y),
                PointerEventKind::Press { .. } | PointerEventKind::Release { .. } => {}
                PointerEventKind::Axis {
                    horizontal, vertical, ..
                } => {
                    let (notches, px) = main_axis(&vertical, &horizontal);
                    self.scroll(notches, px);
                }
            }
        }
    }
}

/// What one scroll event moves by, (wheel notches, px): the axis it mostly goes along. A finger's sideways swipe drifts a
/// little up or down as well, and still counts as the swipe it is. Guard: tests::a_sideways_swipe_that_drifts_still_scrolls
fn main_axis(vertical: &AxisScroll, horizontal: &AxisScroll) -> (f64, f64) {
    let along = |a: &AxisScroll| {
        let notches = if a.value120 != 0 { a.value120 as f64 / 120.0 } else { a.discrete as f64 };
        (notches, a.absolute)
    };
    let (v, h) = (along(vertical), along(horizontal));
    if (h.0.abs(), h.1.abs()) > (v.0.abs(), v.1.abs()) { h } else { v }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        self.shm.as_mut().expect("shm bound when used")
    }
}

/// The screencopy manager's user data (it has no events).
pub struct CopyManager;

impl Dispatch2<scm::ZwlrScreencopyManagerV1, App> for CopyManager {
    fn event(
        &self,
        _: &mut App,
        _: &scm::ZwlrScreencopyManagerV1,
        _: scm::Event,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
    }
}

/// The copy's frame.
pub struct CopyFrame;

impl Dispatch2<scf::ZwlrScreencopyFrameV1, App> for CopyFrame {
    fn event(
        &self,
        app: &mut App,
        frame: &scf::ZwlrScreencopyFrameV1,
        ev: scf::Event,
        _: &Connection,
        qh: &QueueHandle<App>,
    ) {
        let Capture::Copying {
            offer, buf, y_invert, ..
        } = &mut app.capture
        else {
            // given up on (the switcher opened without it): let it go
            if matches!(ev, scf::Event::Ready { .. } | scf::Event::Failed) {
                frame.destroy();
            }
            return;
        };
        match ev {
            scf::Event::Buffer {
                format: WEnum::Value(f),
                width,
                height,
                stride,
            } => {
                if offer.is_none() && upload_format(f).is_some() {
                    *offer = Some((f, width, height, stride));
                }
                // version 1-2 send no buffer_done: copy at once
                if frame.version() < 3 {
                    start_copy(app, frame, qh);
                }
            }
            scf::Event::BufferDone => start_copy(app, frame, qh),
            scf::Event::Flags { flags: WEnum::Value(f) } => *y_invert = f.contains(scf::Flags::YInvert),
            scf::Event::Ready { .. } => {
                frame.destroy();
                let taken = std::mem::replace(&mut app.capture, Capture::Failed);
                if let Capture::Copying {
                    buf: Some((mut pool, b)),
                    offer: Some(o),
                    y_invert,
                    output,
                    ..
                } = taken
                {
                    app.captured(&mut pool, o, y_invert, output);
                    b.destroy();
                }
            }
            scf::Event::Failed => {
                frame.destroy();
                if let Capture::Copying { buf: Some((_, b)), .. } = std::mem::replace(&mut app.capture, Capture::Failed)
                {
                    b.destroy();
                }
                eprintln!(
                    "liascape-switcher: the compositor didn't copy the desktop: the backdrop is dimmed, not blurred"
                );
                app.dirty = true;
            }
            _ => {
                let _ = buf;
            }
        }
    }
}

/// The offered buffer's in: make one like it and ask for the copy.
fn start_copy(app: &mut App, frame: &scf::ZwlrScreencopyFrameV1, qh: &QueueHandle<App>) {
    let Capture::Copying {
        offer: Some((format, w, h, stride)),
        buf,
        ..
    } = &mut app.capture
    else {
        if matches!(app.capture, Capture::Copying { offer: None, .. }) {
            // nothing the blur can read: dim alone
            eprintln!(
                "liascape-switcher: the desktop's copy comes in no format the blur reads: the backdrop is dimmed, \
                 not blurred"
            );
            frame.destroy();
            app.capture = Capture::Failed;
        }
        return;
    };
    if buf.is_some() {
        return;
    }
    let Some(shm) = &app.shm else { return };
    let len = (*stride as usize) * (*h as usize);
    match RawPool::new(len, shm) {
        Ok(mut pool) => {
            let b = pool.create_buffer(0, *w as i32, *h as i32, *stride as i32, *format, CopyBuf, qh);
            frame.copy(&b);
            *buf = Some((pool, b));
        }
        Err(e) => {
            eprintln!("liascape-switcher: no memory for the desktop's copy: {e}");
            frame.destroy();
            app.capture = Capture::Failed;
        }
    }
}

/// The copy's shm buffer (its release means nothing here).
pub struct CopyBuf;

impl Dispatch2<wl_buffer::WlBuffer, App> for CopyBuf {
    fn event(&self, _: &mut App, _: &wl_buffer::WlBuffer, _: wl_buffer::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    sctk::registry_handlers![OutputState, SeatState];
}

sctk::delegate_registry!(App);
sctk::delegate_dispatch2!(App);

#[cfg(test)]
mod tests {
    use super::*;

    fn finger(px: f64) -> AxisScroll {
        AxisScroll { absolute: px, ..Default::default() }
    }

    #[test]
    fn a_sideways_swipe_that_drifts_still_scrolls() {
        // a touchpad: 12 px to the right, half a px down with it
        assert_eq!(main_axis(&finger(0.5), &finger(12.0)), (0.0, 12.0));
        assert_eq!(main_axis(&finger(-0.5), &finger(-12.0)), (0.0, -12.0));
        assert_eq!(main_axis(&finger(9.0), &finger(-2.0)), (0.0, 9.0), "mostly down");
        // a wheel, and one tilted sideways
        let notch = |v: i32| AxisScroll { absolute: 15.0, value120: v, ..Default::default() };
        assert_eq!(main_axis(&notch(120), &AxisScroll::default()), (1.0, 15.0));
        assert_eq!(main_axis(&AxisScroll::default(), &notch(60)), (0.5, 15.0));
        // an older compositor's whole steps
        let step = AxisScroll { discrete: 1, ..Default::default() };
        assert_eq!(main_axis(&step, &AxisScroll::default()).0, 1.0);
    }
}
