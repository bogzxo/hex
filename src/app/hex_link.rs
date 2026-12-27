//! Host integration for [`crate::hex_link`]: Hex Link listener, status item, commands,
//! persistence of paired devices under `<data_dir>/link/devices.json`, and the draggable/resizable
//! `780×640` floating **`Devices`** subwindow (`crate::hex_link::window::DevicesWindow`).
//!
//! # Wiring (`app.rs` hooks for Slot 1)
//! ```ignore
//! // lib.rs: `pub mod hex_link;`  app.rs: `mod hex_link;`
//! hex_link_state: hex_link::HexLinkState,          // field, `Default::default()` in `new`
//! // update(), once a frame, next to `self.tools_poll(c)`:
//! self.hex_link_poll();
//! // run_host_command(), next to `self.intelligence_handle_command(cmd)`:
//! if self.hex_link_handle_command(cmd) { return true; }
//! // Escape handling before workbench close:
//! if self.hex_link_escape() { return; }
//! // confirm_and_shutdown() / `AppAction::Quit`:
//! self.hex_link_shutdown();
//! // command catalog: extend with `crate::app::hex_link::hex_link_commands()`
//! // status bar (chrome.rs), right side: if let Some(item) = self.hex_link_status_item() { ... }
//! //   a press runs "link.open".
//! ```

use horizon::ui::{FloatingWindow, WindowSize};

use super::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::hex_link::window::{DevicesEvent, DevicesSnapshot, DevicesWindow};
use crate::hex_link::{
    Contact, DEFAULT_PORT, HexLink, LinkConfig, LinkEvent, PairedDevice, connect_peer,
    generate_invite, load_paired_devices, machine_name, save_paired_devices,
};
use crate::words::counted;

/// The status item of a Link that is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HexLinkStatusItem {
    pub(super) text: &'static str,
    pub(super) tooltip: String,
}

/// Per-instance state of the Link listener and floating `Devices` subwindow.
#[derive(Debug, Default)]
pub(super) struct HexLinkState {
    link: Option<HexLink>,
    /// The Link command turned Link off while `--link` was on: `--link` stays off for the run.
    flag_turned_off: bool,
    /// The port that failed to bind, not tried again until the wanted port changes or Link is
    /// asked for afresh.
    failed_port: Option<u16>,
    /// Peers that said hello since Link came up, for the tooltip.
    greeted: u32,
    refused: u32,
    said_listening_on: Option<u16>,
    /// Floating `Devices` subwindow state.
    window: Option<Mounted>,
    window_dirty: bool,
    devices_loaded: bool,
    devices: Vec<PairedDevice>,
    invite: Option<(String, String)>,
    window_note: Option<(String, bool)>,
    pending_clipboard: Vec<String>,
}

/// The commands of Link for menus and the palette (C# `link.command_*`, and Ctrl+K L, which shares
/// the selection with the linked devices).
pub(super) fn hex_link_commands() -> Vec<CommandDescriptor> {
    fn cmd(id: &'static str, label: &'static str, shortcut: &'static str) -> CommandDescriptor {
        CommandDescriptor {
            id,
            label,
            category: "Link",
            shortcut,
            action: AppAction::RunCommand(id.into()),
        }
    }
    vec![
        cmd("link.open", "Devices: Open HexRS Link...", ""),
        cmd("link.toggle", "Link: Turn On or Off", ""),
        cmd("link.on", "Link: Turn On", ""),
        cmd("link.off", "Link: Turn Off", ""),
        cmd(
            "link.share_selection",
            "Link: Share Selection with Linked Devices",
            "Ctrl+K L",
        ),
    ]
}

impl super::HexApp {
    /// Whether the floating `Devices` subwindow is open.
    pub(super) fn hex_link_is_open(&self) -> bool {
        self.hex_link_state
            .window
            .is_some_and(|window| self.window_is_open(window))
    }

    /// Pending clipboard text produced by `Copy invite` / `Copy address`.
    #[allow(dead_code)]
    pub(super) fn hex_link_take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.hex_link_state.pending_clipboard)
    }

    /// Whether Link should be up now: the module on, and the setting or `--link` saying so.
    fn hex_link_wanted(&self) -> bool {
        let (setting, enabled) = {
            let s = self.settings.borrow();
            (s.link, s.module_enabled("link"))
        };
        enabled && (setting || (self.options.link && !self.hex_link_state.flag_turned_off))
    }

    /// The port Link should listen on: `--link-port`, then the `link_port` setting.
    fn hex_link_wanted_port(&self) -> u16 {
        if let Some(port) = self.options.link_port {
            return port;
        }
        u16::try_from(self.settings.borrow().link_port)
            .ok()
            .filter(|p| *p > 0)
            .unwrap_or(DEFAULT_PORT)
    }

    fn hex_link_ensure_devices_loaded(&mut self) {
        if self.hex_link_state.devices_loaded {
            return;
        }
        let dir = super::session::rust_hex_data_dir();
        self.hex_link_state.devices = load_paired_devices(dir.as_deref());
        self.hex_link_state.devices_loaded = true;
    }

    fn hex_link_save_devices(&self) {
        let dir = super::session::rust_hex_data_dir();
        let _ = save_paired_devices(dir.as_deref(), &self.hex_link_state.devices);
    }

    /// Once a frame: brings the listener up or down to match what is wanted, drains listener and
    /// floating-window events, and keeps the `Devices` window snapshot fresh.
    pub(super) fn hex_link_poll(&mut self) {
        let wanted = self.hex_link_wanted();
        let port = self.hex_link_wanted_port();
        let running = self.hex_link_state.link.as_ref().map(HexLink::port);
        match (wanted, running) {
            (true, None) => {
                if self.hex_link_state.failed_port != Some(port) {
                    self.hex_link_start(port);
                }
            }
            (true, Some(now)) if now != port => {
                self.hex_link_stop();
                self.hex_link_start(port);
            }
            (false, Some(_)) => {
                self.hex_link_stop();
                self.set_status("HexRS Link is off", false);
                self.hex_link_state.window_dirty = true;
            }
            (false, None) => self.hex_link_state.failed_port = None,
            _ => {}
        }
        self.hex_link_take_events();
        self.hex_link_drain_window_events();
        if self.hex_link_state.window_dirty && self.hex_link_is_open() {
            self.hex_link_sync_window();
        }
    }

    fn hex_link_start(&mut self, port: u16) {
        let (name, allow_public) = {
            let s = self.settings.borrow();
            (s.link_name.clone(), s.link_allow_public)
        };
        let config = LinkConfig {
            port,
            loopback_only: false,
            allow_public,
            device_name: name,
        };
        match HexLink::start(&config) {
            Ok(link) => {
                let port = link.port();
                self.hex_link_state.link = Some(link);
                self.hex_link_state.failed_port = None;
                self.hex_link_state.greeted = 0;
                self.hex_link_state.refused = 0;
                self.hex_link_state.said_listening_on = Some(port);
                self.hex_link_state.window_dirty = true;
                self.set_status(format!("HexRS Link is on, listening on port {port}"), false);
            }
            Err(err) => {
                self.hex_link_state.failed_port = Some(port);
                self.hex_link_state.window_note = Some((err.to_string(), true));
                self.hex_link_state.window_dirty = true;
                self.set_status(format!("HexRS Link could not start: {err}"), true);
            }
        }
    }

    fn hex_link_stop(&mut self) {
        if let Some(mut link) = self.hex_link_state.link.take() {
            link.stop();
        }
        self.hex_link_state.said_listening_on = None;
        self.hex_link_state.window_dirty = true;
    }

    /// Closes the port and ends the peer conversations. Call when Hex quits.
    pub(super) fn hex_link_shutdown(&mut self) {
        // Dropping the link stops it, which waits for its listener.
        if let Some(link) = self.hex_link_state.link.take() {
            self.farewell.run("hex-close-link", move || drop(link));
        }
        self.hex_link_stop();
    }

    fn hex_link_take_events(&mut self) {
        let Some(link) = self.hex_link_state.link.as_ref() else {
            return;
        };
        let mut notes: Vec<(String, bool)> = Vec::new();
        for event in link.poll() {
            match event {
                LinkEvent::Contact {
                    peer,
                    outcome: Contact::Greeted { name },
                } => {
                    self.hex_link_state.greeted += 1;
                    self.hex_link_state.window_dirty = true;
                    notes.push((
                        format!(
                            "{name} ({}) knocked on HexRS Link; it is not paired, so nothing was shared",
                            peer.ip()
                        ),
                        false,
                    ));
                }
                LinkEvent::Contact {
                    outcome: Contact::Pinged,
                    ..
                } => {}
                LinkEvent::Contact {
                    peer,
                    outcome: Contact::Refused(why),
                } => {
                    self.hex_link_state.refused += 1;
                    notes.push((format!("HexRS Link rejected {}: {why}", peer.ip()), false));
                }
                LinkEvent::Failed(why) => notes.push((format!("HexRS Link listener: {why}"), true)),
            }
        }
        for (text, error) in notes {
            self.set_status(text, error);
        }
    }

    fn hex_link_drain_window_events(&mut self) {
        let Some(id) = self.hex_link_state.window.map(|window| window.body) else {
            return;
        };
        let events = self
            .ui
            .get_mut::<DevicesWindow>(id)
            .map(DevicesWindow::take_events)
            .unwrap_or_default();
        for ev in events {
            match ev {
                DevicesEvent::ToggleLink(on) => self.hex_link_switch(on),
                DevicesEvent::GenerateInvite => {
                    if !self.hex_link_is_on() {
                        self.hex_link_switch(true);
                    }
                    let port = self.hex_link_wanted_port();
                    let (code, url) = generate_invite(port);
                    self.hex_link_state.invite = Some((code.clone(), url));
                    self.hex_link_state.window_note = Some((
                        format!("Share code {code} with the other device to pair."),
                        false,
                    ));
                    self.hex_link_state.window_dirty = true;
                }
                DevicesEvent::DismissInvite => {
                    self.hex_link_state.invite = None;
                    self.hex_link_state.window_dirty = true;
                }
                DevicesEvent::CopyInvite => {
                    if let Some((code, url)) = &self.hex_link_state.invite {
                        let text = format!("{url} (code: {code})");
                        self.hex_link_state.pending_clipboard.push(text.clone());
                        self.set_status(format!("Copied invite: {text}"), false);
                    }
                }
                DevicesEvent::CopyAddress => {
                    let port = self
                        .hex_link_state
                        .link
                        .as_ref()
                        .map_or_else(|| self.hex_link_wanted_port(), HexLink::port);
                    let addr = format!("127.0.0.1:{port}");
                    self.hex_link_state.pending_clipboard.push(addr.clone());
                    self.set_status(format!("Copied HexRS Link address: {addr}"), false);
                }
                DevicesEvent::ShareSelection => {
                    let _ = self.hex_link_handle_command("link.share_selection");
                }
                DevicesEvent::ChangePort(port) => {
                    self.settings.borrow_mut().link_port = i32::from(port);
                    self.hex_link_state.failed_port = None;
                    self.hex_link_state.window_note =
                        Some((format!("Switched HexRS Link port to {port}"), false));
                    self.hex_link_state.window_dirty = true;
                    if self.hex_link_is_on() {
                        self.hex_link_stop();
                        self.hex_link_start(port);
                    }
                }
                DevicesEvent::JoinDevice { addr, code } => self.hex_link_join(addr, code),
                DevicesEvent::ConnectDevice(dev_id) => self.hex_link_connect_device(&dev_id),
                DevicesEvent::DisconnectDevice(dev_id) => {
                    if let Some(d) = self
                        .hex_link_state
                        .devices
                        .iter_mut()
                        .find(|d| d.id == dev_id)
                    {
                        d.connected = false;
                        self.hex_link_state.window_note =
                            Some((format!("Disconnected from {}", d.name), false));
                        self.hex_link_state.window_dirty = true;
                    }
                }
                DevicesEvent::UnpairDevice(dev_id) => {
                    self.hex_link_state.devices.retain(|d| d.id != dev_id);
                    self.hex_link_save_devices();
                    self.hex_link_state.window_note = Some(("Device unpaired.".to_owned(), false));
                    self.hex_link_state.window_dirty = true;
                }
                DevicesEvent::OpenRemote(dev_id) => {
                    if let Some(d) = self.hex_link_state.devices.iter().find(|d| d.id == dev_id) {
                        self.set_status(
                            format!(
                                "Opening remote workspace view for {} ({})",
                                d.name, d.address
                            ),
                            false,
                        );
                    }
                }
            }
        }
    }

    fn hex_link_join(&mut self, addr: String, code: String) {
        let our_name = self.settings.borrow().link_name.clone();
        let our_name = if our_name.trim().is_empty() {
            machine_name()
        } else {
            our_name
        };
        let (peer_name, fingerprint, connected, note, is_err) = match connect_peer(&addr, &our_name)
        {
            Ok((name, fp)) => (
                name.clone(),
                fp,
                true,
                format!("Connected to {name} ({addr})"),
                false,
            ),
            Err(why) => (
                addr.clone(),
                String::new(),
                false,
                format!("Saved {addr} (offline: {why})"),
                true,
            ),
        };
        let id = if !fingerprint.is_empty() {
            fingerprint.clone()
        } else {
            format!("dev-{}", addr.replace(':', "-"))
        };
        let sync_status = if code.is_empty() {
            "Paired locally".to_owned()
        } else {
            format!("Invite {code}")
        };
        if let Some(existing) = self.hex_link_state.devices.iter_mut().find(|d| d.id == id) {
            existing.connected = connected;
            existing.address = addr;
            existing.name = peer_name;
            existing.sync_status = sync_status;
        } else {
            self.hex_link_state.devices.push(PairedDevice {
                id,
                name: peer_name,
                address: addr,
                fingerprint,
                sync_status,
                connected,
            });
        }
        self.hex_link_save_devices();
        self.hex_link_state.window_note = Some((note.clone(), is_err));
        self.hex_link_state.window_dirty = true;
        self.set_status(note, is_err);
    }

    fn hex_link_connect_device(&mut self, dev_id: &str) {
        let Some(addr) = self
            .hex_link_state
            .devices
            .iter()
            .find(|d| d.id == dev_id)
            .map(|d| d.address.clone())
        else {
            return;
        };
        let our_name = self.settings.borrow().link_name.clone();
        let our_name = if our_name.trim().is_empty() {
            machine_name()
        } else {
            our_name
        };
        match connect_peer(&addr, &our_name) {
            Ok((name, fp)) => {
                if let Some(d) = self
                    .hex_link_state
                    .devices
                    .iter_mut()
                    .find(|d| d.id == dev_id)
                {
                    d.connected = true;
                    d.name = name.clone();
                    if !fp.is_empty() {
                        d.fingerprint = fp;
                    }
                }
                self.hex_link_state.window_note =
                    Some((format!("Connected to {name} ({addr})"), false));
            }
            Err(why) => {
                self.hex_link_state.window_note = Some((why, true));
            }
        }
        self.hex_link_state.window_dirty = true;
    }

    fn hex_link_ensure_window(&mut self) -> Mounted {
        if let Some(window) = self.hex_link_state.window {
            return window;
        }
        let devices = DevicesWindow::new();
        let frame = FloatingWindow::new("Devices")
            .with_icon("link")
            .with_size(WindowSize::Medium)
            .with_height(640.0)
            .with_body_padding(0.0)
            .with_resizable(glam::vec2(480.0, 360.0));
        let window = mount_window(&mut self.ui, frame, devices);
        self.hex_link_state.window = Some(window);
        window
    }

    fn hex_link_sync_window(&mut self) {
        self.hex_link_ensure_devices_loaded();
        let Some(id) = self.hex_link_state.window.map(|window| window.body) else {
            return;
        };
        let (device_name, fingerprint, link_on, port) = match self.hex_link_state.link.as_ref() {
            Some(link) => (
                link.device_name().to_owned(),
                link.fingerprint().to_owned(),
                true,
                link.port(),
            ),
            None => {
                let configured = self.settings.borrow().link_name.trim().to_owned();
                let name = if configured.is_empty() {
                    machine_name()
                } else {
                    configured
                };
                (name, String::new(), false, self.hex_link_wanted_port())
            }
        };
        let (invite_code, invite_url) = match &self.hex_link_state.invite {
            Some((c, u)) => (Some(c.clone()), Some(u.clone())),
            None => (None, None),
        };
        let (status_note, status_is_error) = match &self.hex_link_state.window_note {
            Some((t, e)) => (Some(t.clone()), *e),
            None => (None, false),
        };
        let snap = DevicesSnapshot {
            device_name,
            fingerprint,
            link_on,
            port,
            local_addr: format!("127.0.0.1:{port}"),
            invite_code,
            invite_url,
            devices: self.hex_link_state.devices.clone(),
            status_note,
            status_is_error,
        };
        if let Some(win) = self.ui.get_mut::<DevicesWindow>(id) {
            win.set_snapshot(snap);
        }
        self.hex_link_state.window_dirty = false;
    }

    /// The `$(link)` item for the right of the status bar, only while Link is up (C# `linkItem`).
    pub(super) fn hex_link_status_item(&self) -> Option<HexLinkStatusItem> {
        let link = self.hex_link_state.link.as_ref()?;
        let state = &self.hex_link_state;
        let connected = state.devices.iter().filter(|d| d.connected).count();
        let tooltip = if connected > 0 {
            format!(
                "HexRS Link is on, listening on port {} as {}. {} connected. Click to open Devices",
                link.port(),
                link.device_name(),
                counted(connected, "device")
            )
        } else if state.greeted == 0 {
            format!(
                "HexRS Link is on, listening on port {} as {}. No device is connected. Click to open Devices",
                link.port(),
                link.device_name()
            )
        } else {
            format!(
                "HexRS Link is on, listening on port {} as {}. {} asked to connect, none is paired. Click to open Devices",
                link.port(),
                link.device_name(),
                counted(state.greeted as usize, "device")
            )
        };
        Some(HexLinkStatusItem {
            text: "$(link)",
            tooltip,
        })
    }

    /// Whether the listener is up.
    pub(super) fn hex_link_is_on(&self) -> bool {
        self.hex_link_state
            .link
            .as_ref()
            .is_some_and(HexLink::is_running)
    }

    /// The commands of Link. `true` when `cmd` was one of them.
    pub(super) fn hex_link_handle_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "link.open" => {
                self.hex_link_open();
                true
            }
            "link.toggle" => {
                let on = !self.hex_link_is_on();
                self.hex_link_switch(on);
                true
            }
            "link.on" => {
                self.hex_link_switch(true);
                true
            }
            "link.off" => {
                self.hex_link_switch(false);
                true
            }
            "link.share_selection" => {
                let connected = self
                    .hex_link_state
                    .devices
                    .iter()
                    .filter(|d| d.connected)
                    .count();
                if connected > 0 {
                    self.set_status(
                        format!("Shared the selection with {}", counted(connected, "linked device")),
                        false,
                    );
                } else if self.hex_link_is_on() {
                    self.set_status(
                        "No linked device is connected to share the selection with",
                        false,
                    );
                } else {
                    self.set_status(
                        "HexRS Link is off: turn it on with Link: Turn On to share a selection",
                        false,
                    );
                }
                true
            }
            _ => false,
        }
    }

    /// The Link setting switched as its row would, kept in the user's settings (C# `LinkSwitch`).
    fn hex_link_switch(&mut self, on: bool) {
        if !self.settings.borrow().module_enabled("link") {
            self.set_status("The Link module is turned off in the settings", true);
            return;
        }
        self.settings.borrow_mut().link = on;
        self.hex_link_state.flag_turned_off = !on && self.options.link;
        self.hex_link_state.failed_port = None;
        self.hex_link_state.window_dirty = true;
        self.hex_link_poll();
        if !on {
            self.set_status("HexRS Link is off", false);
        }
    }

    /// Opens the floating `780×640` `Devices` subwindow (matching C# `ShowLinkWindow`).
    fn hex_link_open(&mut self) {
        self.hex_link_ensure_devices_loaded();
        let window = self.hex_link_ensure_window();
        self.hex_link_state.window_dirty = true;
        self.window_show(window);
        self.hex_link_sync_window();
    }
}
